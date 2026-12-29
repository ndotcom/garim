### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Einstellungen
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Kamera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Standardkamera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Standardkamera ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · nicht verbunden
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Kamera ohne Namen
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = Die verwendete Kamera wechselt, nachdem die Video-App die Verbindung getrennt hat.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Wenn kein Gesicht gefunden wird
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Ganzes Bild weichzeichnen
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Video ausschalten
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Letzte Szene einfrieren
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Unverändert zeigen
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Nicht verwendet, solange die Abdeckung auf „Aus“ steht
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Wenn kein Gesicht gefunden wird, wird das ganze Bild stark weichgezeichnet.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Wenn kein Gesicht gefunden wird, wird das ganze Bild schwarz.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Lässt sich das Gesicht nicht abdecken, etwa bei starker Drehung, hält das Bild bei der letzten abgedeckten Szene an.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Auch wenn kein Gesicht gefunden wird, wird das Bild unverändert und ohne Abdeckung gesendet.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Bild unverändert zeigen, wenn kein Gesicht gefunden wird?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Solange kein Gesicht gefunden wird, geht das Bild ohne Abdeckung unverändert an die Meeting-App.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Solange das Fenster von Garim minimiert ist, geschlossen ist (Garim läuft dann im Infobereich weiter) oder „Einstellungen“, „Hilfe“ oder einen aus den Einstellungen geöffneten Bildschirm zeigt, wird diese Einstellung nicht verwendet: Nach kurzer Zeit wird stattdessen „Ganzes Bild weichzeichnen“ verwendet.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Abgedeckt lassen
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Unverändert zeigen
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Größe der Abdeckung
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Großzügig
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Knapp
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Sehr großzügig
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Systemsprache verwenden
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
settings-language-note = Wird beim nächsten Öffnen von Garim übernommen.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Automatische Updates
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Ein
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Aus
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim lädt neue Versionen selbst herunter. Wenn Sie sein Fenster öffnen, weist es darauf hin und bittet dann Windows, sie zu installieren.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = Die Geschichte hinter Garim

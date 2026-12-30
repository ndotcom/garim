### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Gesicht abgedeckt
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Gesicht abgedeckt · { $app }
state-badge-resting = Ruht
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Vorschau läuft
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Kamera wird geschlossen
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Kamera noch von Garim belegt
state-badge-setup-needed = Einrichtung nötig
state-badge-normal-camera = Normale Kamera in Verwendung
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Normale Kamera in Verwendung · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Gesicht wird gesucht
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Gesicht wird gesucht · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Angehalten
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Wird vorbereitet
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Wird vorbereitet · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Niemand im Bild
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Niemand im Bild · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Abdecken nicht möglich
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Bild einer anderen App
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Nicht verbunden
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Kamera prüfen
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Keine Kamera
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Kamera prüfen
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Abdeckung aus
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Abdeckung aus · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Ihr Gesicht ist in { $app } nicht abgedeckt zu sehen
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Kein Gesicht gefunden, daher wird das Bild weichgezeichnet
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Kein Gesicht gefunden. Das Bild bleibt weichgezeichnet, solange Garim nicht bestätigen kann, dass sein Symbol im Infobereich ist
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Kein Gesicht gefunden, daher wird ein schwarzes Bild gesendet
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Kein Gesicht gefunden, daher wird das letzte Bild als Standbild gesendet
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Kein Gesicht gefunden, daher wird das Bild unverändert gesendet
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Die Maske kann gerade nicht eingeblendet werden, daher wird das letzte Bild als Standbild gesendet
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = Das Gesicht hat noch keine Maske, daher wird es weichgezeichnet
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = Die Abdeckung „Maske“ kann nicht verwendet werden, daher werden Gesichter weichgezeichnet
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Ein Gesicht hat gerade keine Maske und ist daher zu sehen
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Die Abdeckung steht auf „Aus“, das ist aber nicht wirksam, solange Garim nicht bestätigen kann, dass sein Symbol im Infobereich ist
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = Der Hintergrund wird vorbereitet, daher wird das ganze Bild weichgezeichnet
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = Der Hintergrund wird vorbereitet, daher wird nur das Hintergrundbild gesendet
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = Der Hintergrund wird vorbereitet, daher wird nur ein einfarbiges Bild gesendet
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = Der Hintergrundeffekt kann nicht ausgeführt werden, daher wird das ganze Bild weichgezeichnet
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = Der Hintergrundeffekt kann nicht ausgeführt werden, daher wird nur das Hintergrundbild gesendet
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = Der Hintergrundeffekt kann nicht ausgeführt werden, daher wird nur ein einfarbiges Bild gesendet
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Bilder über 15 MB können nicht verwendet werden
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Bilder mit einer Seite über 4096 Pixel können nicht verwendet werden
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Diese Datei kann nicht als PNG- oder JPEG-Bild gelesen werden
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = Dieses Bild enthält nichts, was sich zeichnen lässt
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Ihr Bild konnte nicht gespeichert werden und wird daher nicht verwendet
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Die Kopie des Bildes konnte nicht entfernt werden
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Ihr Bild wurde nicht gefunden. Wählen Sie es erneut aus
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Ihr Bild deckt das Gesicht nicht ganz ab
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Kein Gesicht gefunden. Mit der aktuellen Einstellung würde das Bild unverändert gesendet
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim hat angehalten. Die Meeting-App zeigt vielleicht noch Ihr letztes Bild, Gesicht ohne Abdeckung
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Die Abdeckung steht auf „Aus“, daher werden Gesichter ohne Abdeckung gesendet
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Die Abdeckung steht auf „Aus“. Gesichter werden nicht abgedeckt
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim sendet kein Video
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Gesichter konnten nicht abgedeckt werden, daher wurde die Kamera ausgeschaltet
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim konnte das Öffnen der Kamera nicht vorbereiten. Erneut versuchen oder Garim beenden und erneut öffnen
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Das Abdecken von Gesichtern konnte nicht gestartet werden, daher wird ein leeres Bild gesendet
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Eine andere App sendet Bilder an Garim Camera. Das ist nicht das Bild von Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim kann das Bild nicht an Garim Camera senden. An Meeting-Apps wird nichts gesendet
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Die Kamera kann nicht geöffnet werden. Möglicherweise verwendet eine andere App sie, oder sie wurde getrennt
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = Die Kamera liefert kein Bild, das Garim verwenden kann
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Es ist keine Kamera angeschlossen. Schließen Sie eine an und klicken Sie dann auf „Erneut versuchen“
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim kann das Bildformat dieser Kamera nicht verwenden
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Das Abdecken von Gesichtern konnte nicht gestartet werden. Die Kamera wurde nicht eingeschaltet
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim startet, sobald Sie den Zugriff auf die Kamera erlauben
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = Die ausgewählte Kamera wurde nicht gefunden. Schließen Sie sie an oder wählen Sie eine andere aus
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim belegt die Kamera noch. Wenn Sie Garim beenden, wird sie frei
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Wählen Sie Garim Camera in den Kameraeinstellungen Ihrer Meeting-App aus
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Diese Kopie von Garim kann sich nicht selbst aktualisieren. Unter „Einstellungen“ > „Version“ steht, was zu tun ist
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = Das Update wurde nicht installiert. Unter „Einstellungen“ > „Version“ steht, was zu tun ist
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Hinweis schließen

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Kamerazugriff ist aus
        [windows] Kamerazugriff ist aus
       *[linux] Keine Berechtigung zum Öffnen der Kamera
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Erlauben Sie Garim in den Systemeinstellungen den Zugriff auf die Kamera. Beenden Sie Garim danach und öffnen Sie es erneut
        [windows] Schalten Sie in den Einstellungen den Kamerazugriff für Desktop-Apps ein
       *[linux] Prüfen Sie, ob Ihr Konto die Kamera verwenden darf
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Kameraeinstellungen öffnen
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Anleitung
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Erneut versuchen
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Kamera wählen

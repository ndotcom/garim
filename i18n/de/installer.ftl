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
installer-no-close-applications = Das Setup von Garim schließt keine anderen Apps. Führen Sie es erneut aus, ohne die Option (/CLOSEAPPLICATIONS) oder die Einstellungsdatei, die es anweist, sie zu schließen.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim ist geöffnet. Beenden Sie es über sein Symbol im Infobereich und versuchen Sie es erneut.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Apps, die Garim Camera verwenden: { $names }. Schließen Sie alle Fenster jeder dieser Apps und versuchen Sie es erneut. Erscheint diese Meldung wieder, warten Sie eine Minute und versuchen Sie es erneut.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Apps, die Garim Camera verwenden: { $names } und weitere. Schließen Sie alle Fenster jeder dieser Apps und versuchen Sie es erneut. Erscheint diese Meldung wieder, warten Sie eine Minute und versuchen Sie es erneut.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Eine App in einem anderen Konto verwendet Garim Camera. Melden Sie sich von diesem Konto ab oder schließen Sie dort Browser und Meeting-Apps, und versuchen Sie es erneut.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim oder eine App, die seit ihrem Start eine Kamera verwendet hat (ein Browser oder eine Meeting-App), ist noch geöffnet. Schließen Sie alle ihre Fenster und versuchen Sie es erneut. Erscheint diese Meldung wieder, warten Sie eine Minute und versuchen Sie es erneut. Garim wird möglicherweise auch in einem anderen Konto ausgeführt.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Eine neuere Version von Garim ist bereits installiert. Entfernen Sie sie zuerst, um diese Version zu installieren.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim wird nur in seinen eigenen Ordner unter „Programme“ (Program Files) installiert.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Der Garim-Ordner hat ungewöhnliche Berechtigungen. Entfernen Sie den Ordner und führen Sie das Setup erneut aus.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Das Setup von Garim benötigt 64-Bit-Windows 10 Version 21H2 oder neuer auf einem Intel- oder AMD-Prozessor (x64). Dieser Computer erfüllt diese Voraussetzung nicht.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Das Setup von Garim für Arm benötigt Windows 11 auf einem Arm-Prozessor (ARM64). Dieser Computer erfüllt diese Voraussetzung nicht.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Lesen Sie die README, falls diese Version von Garim nicht signiert ist.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Ihre Einstellungen wurden beibehalten.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Öffnen Sie Garim über das Startmenü.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim benötigt die Microsoft Visual C++-Laufzeitbibliothek, eine kostenlose Komponente von Microsoft, die auf diesem Computer noch fehlt oder nur in einer älteren Version vorhanden ist. Sie wird einmal pro Computer installiert. Laden Sie sie von der unten angegebenen Adresse herunter, installieren Sie sie und führen Sie dann das Setup von Garim erneut aus.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Herunterladen und installieren
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Damit wird die Microsoft Visual C++-Laufzeitbibliothek von Microsoft unter der oben angegebenen Adresse heruntergeladen und installiert. Es handelt sich um Software von Microsoft, für die die Bedingungen von Microsoft gelten.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Wird von Microsoft heruntergeladen...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Das Installationsprogramm von Microsoft wird ausgeführt...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Die Laufzeitbibliothek ist installiert. Klicken Sie auf „Installieren“, um fortzufahren.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Die Laufzeitbibliothek ist installiert. Klicken Sie auf „Installieren“, um fortzufahren, und starten Sie Windows neu, bevor Sie Garim öffnen.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Eine andere Installation lief, oder das Installationsprogramm von Microsoft wurde geschlossen. Warten Sie einen Moment und klicken Sie erneut auf die Schaltfläche.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Die Laufzeitbibliothek konnte nicht heruntergeladen oder installiert werden. Installieren Sie sie selbst von der oben angegebenen Adresse und klicken Sie dann auf „Installieren“.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Die Laufzeitbibliothek ist noch nicht installiert. Verwenden Sie die Schaltfläche oben oder installieren Sie sie selbst von der oben angegebenen Adresse, und klicken Sie dann auf „Installieren“.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Die Laufzeitbibliothek ist noch nicht installiert. Installieren Sie sie selbst von der oben angegebenen Adresse und klicken Sie dann auf „Installieren“.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim benötigt die Microsoft Visual C++-Laufzeitbibliothek, eine kostenlose Komponente von Microsoft, die auf diesem Computer noch fehlt oder nur in einer älteren Version vorhanden ist. Sie wird einmal pro Computer installiert.

# The page that says what Setup does (English final for all seven keys as read on origin/feat/win-setup-says-what-it-does at 609a64eb, 2026-12-28)
installer-does-title = Was das Setup tut
installer-does-subtitle = Lesen Sie dies, bevor etwas installiert wird.
installer-does-files = Das Setup installiert Garim in einen eigenen Ordner unter Programme (Program Files) und fügt es dem Startmenü hinzu, für alle Benutzer dieses Computers.
installer-does-camera = Es registriert eine Kamera namens Garim Camera für alle Benutzer dieses Computers. Apps, die Kameras auflisten, können sie dann anzeigen.
installer-does-remove = Um all das zu entfernen, deinstallieren Sie Garim über die Liste der installierten Apps von Windows unter Einstellungen > Apps. Der Ordner mit Ihren Einstellungen für Garim bleibt erhalten.
installer-does-update = Bei eingeschalteten automatischen Updates, der Voreinstellung, fragt Garim GitHub, ob es eine neuere Version gibt: kurz nach dem Start und etwa einmal täglich, solange es läuft. Eine neuere Version lädt es selbst herunter und startet, nachdem es in seinem Fenster darauf hingewiesen hat, das Setup dieser Version. Windows bittet Sie dann um Ihre Zustimmung.
installer-does-privacy = Diese Anfragen enthalten über Sie oder diesen Computer nichts, was nicht jede Anfrage enthält: GitHub sieht Ihre Netzwerkadresse, und ein Download zeigt, dass diese Kopie nicht die neueste ist. Um all das auszuschalten, öffnen Sie in Garim die Einstellungen und schalten Sie Automatische Updates aus. Die Datenschutzerklärung:

### Machine-made translation, not read by a native speaker. Corrections are welcome.

# Help (docs/ui-spec.md section 2, item 5): one page of question rows,
# each a title that opens to its paragraphs. One message per identifier in
# `window::help_view::HELP_IDS`. English is the source and the fallback
# language. Quoted Settings labels must stay equal to their Settings
# strings.

# draft (help): not yet confirmed by the maintainer
help-title = Hilfe
# draft (help): not yet confirmed by the maintainer
help-choose-title = Garim Camera auswählen
# draft (help): not yet confirmed by the maintainer
help-choose-1 = Wählen Sie Garim Camera in den Kameraeinstellungen Ihrer Meeting-App aus.
# draft (help): not yet confirmed by the maintainer
help-choose-2 = Bei einem Meeting im Browser wählen Sie Garim Camera aus, wenn die Website oder der Browser fragt, welche Kamera verwendet werden soll.
# draft (help): not yet confirmed by the maintainer
help-missing-title = Garim Camera fehlt in der Liste
# draft (help): not yet confirmed by the maintainer
help-missing-1 = Beenden Sie die Meeting-App vollständig und öffnen Sie sie erneut.
# The next two are shown on macOS only.
# draft (help): not yet confirmed by the maintainer
help-missing-2 = Fehlt sie dann noch immer, beenden Sie Garim und öffnen Sie es erneut. Unter macOS 15 und neuer schalten Sie vorher Garim Camera in den Systemeinstellungen aus und wieder ein. Solange sie ausgeschaltet ist, kann keine App Garim Camera verwenden.
# draft (help): not yet confirmed by the maintainer
help-missing-3 = Hilft das nicht, starten Sie Ihren Mac neu. Ist das Problem dann noch nicht gelöst, entfernen Sie Garim Camera in den Systemeinstellungen, starten Sie Ihren Mac neu und öffnen Sie dann Garim, um Garim Camera erneut zu installieren.
# draft (help): not yet confirmed by the maintainer
help-grey-title = Andere sehen nur ein graues Bild
# draft (help): not yet confirmed by the maintainer
help-grey-1 = Wenn Garim kein Bild hat, das es senden kann, sendet Garim Camera ein graues.
# draft (help): not yet confirmed by the maintainer
help-grey-2 = Prüfen Sie, ob Garim ausgeführt wird, öffnen Sie dann sein Fenster und lesen Sie den angezeigten Status.
# draft (help): not yet confirmed by the maintainer
help-blurred-title = Das ganze Bild ist weichgezeichnet
# draft (help): not yet confirmed by the maintainer
help-blurred-1 = Ist das ganze Bild weichgezeichnet, hat Garim Ihr Gesicht nicht gefunden. Wenden Sie sich dem Bildschirm zu und sorgen Sie für Licht auf Ihrem Gesicht.
# draft (help): not yet confirmed by the maintainer
help-blurred-2 = Was gezeigt wird, wenn kein Gesicht gefunden wird, können Sie in den Einstellungen unter „Wenn kein Gesicht gefunden wird“ ändern.
# draft (help): not yet confirmed by the maintainer
help-mask-blur-title = Ein Gesicht ist weichgezeichnet oder ohne Maske zu sehen, oder das Bild bleibt kurz stehen
# draft (help): not yet confirmed by the maintainer
help-mask-blur-1 = Mit der Abdeckung „Maske“ zeichnet Garim Gesichter nach dem Start der Kamera weich, bis es die erste Maske einblenden kann. Danach zeichnet es nichts mehr weich: Ein Gesicht, für das es keine Maske einblenden kann (jemand, der gerade ins Bild gekommen ist, eine dritte Person, ein zu weit abgewandtes Gesicht), ist ohne Maske zu sehen. Ist eine Maske nicht mehr verlässlich, sendet Garim möglicherweise zunächst für einige Sekunden ein früheres Bild.
# draft (help): not yet confirmed by the maintainer
help-mask-blur-2 = Können Masken gar nicht verwendet werden, bleiben Gesichter weichgezeichnet. Wählen Sie eine andere Abdeckung und dann wieder „Maske“, dann versucht Garim es erneut. Solange das Fenster von Garim geschlossen ist, weist Sie nichts auf dem Bildschirm darauf hin.
# draft (help): not yet confirmed by the maintainer
help-bare-title = Mein Gesicht ist unverändert zu sehen
# draft (help): not yet confirmed by the maintainer
help-bare-1 = Die Meeting-App verwendet möglicherweise eine andere Kamera als Garim Camera. Prüfen Sie ihre Kameraeinstellungen.
# draft (help): not yet confirmed by the maintainer
help-bare-2 = Ist in den Einstellungen „Unverändert zeigen“ ausgewählt, wird das Bild ohne Abdeckung gesendet, solange kein Gesicht gefunden wird.
# draft (help): not yet confirmed by the maintainer
help-bare-off = Ist als Abdeckung „Aus“ ausgewählt, wird das Bild gesendet, ohne dass ein Gesicht abgedeckt wird.
# draft (help): not yet confirmed by the maintainer
help-bare-windows = Solange das Fenster von Garim minimiert ist, geschlossen ist (Garim läuft dann im Infobereich weiter) oder „Einstellungen“, „Hilfe“ oder einen aus den Einstellungen geöffneten Bildschirm zeigt, werden „Unverändert zeigen“ und „Aus“ nicht verwendet. Nach kurzer Zeit werden Gesichter trotz „Aus“ abgedeckt, und statt „Unverändert zeigen“ wird „Ganzes Bild weichzeichnen“ verwendet.
# draft (help): not yet confirmed by the maintainer
help-bare-later = Ist bereits ein Gesicht abgedeckt, wird ein neu auftauchendes Gesicht (jemand, der ins Bild kommt, oder Ihr eigenes Gesicht nach einer schnellen Bewegung) möglicherweise kurz nicht abgedeckt, bis Garim es zuverlässig findet. Ein Gesicht, das Garim nur ab und zu findet, kann unabgedeckt bleiben. Währenddessen zeigt Garim weiterhin an, dass Gesichter abgedeckt werden.
# draft (help): not yet confirmed by the maintainer
help-show-title = Mein Gesicht absichtlich zeigen
# draft (help): not yet confirmed by the maintainer
help-show-1 = Wählen Sie in der Meeting-App Ihre gewohnte Kamera aus.
# draft (help): not yet confirmed by the maintainer
help-show-off = Oder wählen Sie als Abdeckung „Aus“: Gesichter bleiben unabgedeckt, bis Sie wieder eine Abdeckung auswählen oder Garim neu starten.
# draft (help): not yet confirmed by the maintainer
help-stop-title = Video beenden
# draft (help): not yet confirmed by the maintainer
help-stop-1 = Verwenden Sie die eigene Schaltfläche der Meeting-App zum Beenden des Videos.
# draft (help): not yet confirmed by the maintainer
help-exam-title = Prüfungs- und Aufsichtssoftware
# draft (help): not yet confirmed by the maintainer
help-exam-1 = Prüfungs- und Aufsichtssoftware lehnt virtuelle Kameras möglicherweise ab und kann ihre Verwendung als Regelverstoß werten. Es ist nicht gewährleistet, dass Garim mit solcher Software funktioniert.

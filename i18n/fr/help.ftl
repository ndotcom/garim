### Machine-made translation, not read by a native speaker. Corrections are welcome.

# Help (docs/ui-spec.md section 2, item 5): one page of question rows,
# each a title that opens to its paragraphs. One message per identifier in
# `window::help_view::HELP_IDS`. English is the source and the fallback
# language. Quoted Settings labels must stay equal to their Settings
# strings.

# draft (help): not yet confirmed by the maintainer
help-title = Aide
# draft (help): not yet confirmed by the maintainer
help-choose-title = Choisir Garim Camera
# draft (help): not yet confirmed by the maintainer
help-choose-1 = Choisissez Garim Camera dans les réglages de caméra de votre application de visioconférence.
# draft (help): not yet confirmed by the maintainer
help-choose-2 = Pour une réunion dans un navigateur, choisissez Garim Camera lorsque le site ou le navigateur demande quelle caméra utiliser.
# draft (help): not yet confirmed by the maintainer
help-missing-title = Garim Camera n’est pas dans la liste
# draft (help): not yet confirmed by the maintainer
help-missing-1 = Quittez complètement l’application de visioconférence, puis rouvrez-la.
# The next two are shown on macOS only.
# draft (help): not yet confirmed by the maintainer
help-missing-2 = Si elle est toujours absente, quittez Garim et rouvrez-le. Sous macOS 15 et versions ultérieures, désactivez d’abord Garim Camera puis réactivez-la dans Réglages Système. Tant qu’elle est désactivée, aucune application ne peut utiliser Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-missing-3 = Si cela ne suffit pas, redémarrez votre Mac. Si le problème persiste, supprimez Garim Camera dans Réglages Système, redémarrez votre Mac, puis ouvrez Garim pour réinstaller Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-grey-title = Les autres ne voient qu’une image grise
# draft (help): not yet confirmed by the maintainer
help-grey-1 = Lorsque Garim n’a aucune image à envoyer, Garim Camera envoie une image grise.
# draft (help): not yet confirmed by the maintainer
help-grey-2 = Vérifiez que Garim est en cours d’exécution, puis ouvrez sa fenêtre et lisez l’état qu’elle affiche.
# draft (help): not yet confirmed by the maintainer
help-blurred-title = Toute l’image est floue
# draft (help): not yet confirmed by the maintainer
help-blurred-1 = Si toute l’image est floue, Garim n’a pas trouvé votre visage. Placez-vous face à l’écran et éclairez votre visage.
# draft (help): not yet confirmed by the maintainer
help-blurred-2 = Ce qui est affiché quand aucun visage n’est trouvé peut être modifié dans les réglages, sous « Si aucun visage n’est trouvé ».
# draft (help): not yet confirmed by the maintainer
help-mask-blur-title = Un visage est flou ou apparaît sans masque, ou l’image se fige un instant
# draft (help): not yet confirmed by the maintainer
help-mask-blur-1 = Avec le style « Masque », au démarrage de la caméra, Garim floute les visages jusqu’à pouvoir placer le premier masque. Ensuite, il ne floute plus aucun visage : un visage auquel il ne peut pas placer de masque (une personne qui vient d’entrer dans l’image, une troisième personne, un visage trop tourné) apparaît sans masque. Si un masque n’est plus fiable, Garim peut d’abord envoyer une image précédente pendant quelques secondes.
# draft (help): not yet confirmed by the maintainer
help-mask-blur-2 = Si les masques ne peuvent pas du tout être utilisés, les visages restent floutés. Choisissez un autre style, puis de nouveau « Masque », et Garim réessaie. Tant que la fenêtre de Garim est fermée, rien à l’écran ne vous signale que les masques ne peuvent pas être utilisés.
# draft (help): not yet confirmed by the maintainer
help-bare-title = Mon visage apparaît tel quel
# draft (help): not yet confirmed by the maintainer
help-bare-1 = L’application de visioconférence utilise peut-être une autre caméra que Garim Camera. Vérifiez ses réglages de caméra.
# draft (help): not yet confirmed by the maintainer
help-bare-2 = Si « Afficher tel quel » est choisi dans les réglages, l’image est envoyée sans couverture tant qu’aucun visage n’est trouvé.
# draft (help): not yet confirmed by the maintainer
help-bare-off = Si « Désactivé » est choisi comme style de couverture, l’image est envoyée sans qu’aucun visage soit couvert.
# draft (help): not yet confirmed by the maintainer
help-bare-windows = Tant que la fenêtre de Garim est réduite, fermée (Garim continue alors dans la barre d’état système), ou affiche les réglages, l’aide ou un écran ouvert depuis les réglages, « Afficher tel quel » et « Désactivé » ne sont pas utilisés. Dans ce cas, au bout d’un court instant, les visages sont couverts même si « Désactivé » est choisi, et « Flouter toute l’image » remplace « Afficher tel quel ».
# draft (help): not yet confirmed by the maintainer
help-bare-later = Lorsqu’un visage est déjà couvert, un visage qui apparaît (une personne qui entre dans l’image, ou votre propre visage après un mouvement rapide) peut ne pas être couvert pendant un instant, jusqu’à ce que Garim l’ait trouvé de façon stable. Un visage que Garim ne trouve que de temps en temps peut rester non couvert. Pendant ce temps, Garim continue d’indiquer que les visages sont couverts.
# draft (help): not yet confirmed by the maintainer
help-show-title = Montrer mon visage volontairement
# draft (help): not yet confirmed by the maintainer
help-show-1 = Choisissez votre caméra habituelle dans l’application de visioconférence.
# draft (help): not yet confirmed by the maintainer
help-show-off = Ou choisissez « Désactivé » comme style de couverture : les visages restent non couverts jusqu’à ce que vous choisissiez de nouveau un style ou redémarriez Garim.
# draft (help): not yet confirmed by the maintainer
help-stop-title = Arrêter la vidéo
# draft (help): not yet confirmed by the maintainer
help-stop-1 = Utilisez le bouton d’arrêt de la vidéo de l’application de visioconférence elle-même.
# draft (help): not yet confirmed by the maintainer
help-exam-title = Logiciels d’examen et de surveillance d’examen
# draft (help): not yet confirmed by the maintainer
help-exam-1 = Les logiciels d’examen et de surveillance d’examen peuvent refuser les caméras virtuelles et considérer leur utilisation comme une infraction à leurs règles. Garim ne garantit pas de fonctionner avec ces logiciels.

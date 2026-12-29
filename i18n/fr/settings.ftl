### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Réglages
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Caméra
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Caméra par défaut
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Caméra par défaut ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · non connectée
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Caméra sans nom
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = La caméra utilisée change une fois que l’application vidéo s’est déconnectée.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Si aucun visage n’est trouvé
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Flouter toute l’image
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Couper la vidéo
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Figer la dernière scène
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Afficher tel quel
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Non utilisé tant que le style de couverture est « Désactivé »
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Si aucun visage n’est trouvé, toute l’image est fortement floutée.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Si aucun visage n’est trouvé, toute l’image devient noire.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Si le visage ne peut pas être couvert, par exemple de profil, l’image se fige sur la dernière scène couverte.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Même si aucun visage n’est trouvé, l’image est envoyée telle quelle, sans couverture.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Afficher l’image telle quelle si aucun visage n’est trouvé ?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Tant qu’aucun visage n’est trouvé, l’image non couverte est envoyée telle quelle à l’application de visioconférence.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Tant que la fenêtre de Garim est réduite, fermée (Garim continue alors dans la barre d’état système), ou affiche les réglages, l’aide ou un écran ouvert depuis les réglages, ce réglage n’est pas utilisé : au bout d’un court instant, « Flouter toute l’image » le remplace.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Garder couvert
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Afficher tel quel
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Taille de la couverture
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Large
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Ajustée
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Très large
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Suivre la langue du système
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
settings-language-note = Prend effet à la prochaine ouverture de Garim.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Mises à jour automatiques
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Activées
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Désactivées
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim télécharge lui-même les nouvelles versions. Quand vous ouvrez sa fenêtre, il vous prévient, puis demande à Windows de les installer.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = L’histoire de Garim

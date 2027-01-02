### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = J’ai récemment fait la connaissance de quelqu’un de spécial lors d’un rendez-vous arrangé — quelqu’un avec qui j’espère vraiment que les choses marcheront. Il y a peu, elle m’a confié que porter un masque pendant sept heures de cours en visio chaque jour abîmait vraiment sa peau.
about-readme-2 = Je me suis demandé ce que je pouvais faire pour l’aider. Comme écrire du code est à peu près la seule chose que je sache bien faire, j’ai décidé de créer cet outil moi-même. Je me suis dit que ce serait peut-être un peu plus facile si, à l’écran, on avait l’air de porter un masque sans avoir à en mettre un.
about-readme-3 = Comme d’autres ont sans doute le même problème, j’ai décidé de le rendre gratuit pour tout le monde. Au lieu de payer, si cet outil vous aide un tant soit peu, prenez un instant pour nous souhaiter bonne chance. Bonne utilisation !

# draft (A4-6): not yet confirmed by the maintainer
about-author = Créé par
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Nom
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Pseudo
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Je crée des sites web et des applications, et je fais du conseil. Les demandes de développement sont toujours les bienvenues.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Site web
# draft (A4-6): not yet confirmed by the maintainer
about-email = E-mail
# draft (A4-6): not yet confirmed by the maintainer
about-version = Version

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Vérifier maintenant
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Un appui sur ce bouton demande une fois à GitHub si une nouvelle version existe. GitHub et les autorités qui garantissent son certificat peuvent voir l’adresse IP de cet ordinateur, et le serveur DNS du réseau peut voir quel site est demandé.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim demande environ une fois par jour à GitHub si une nouvelle version existe. GitHub et les autorités qui garantissent son certificat peuvent voir l’adresse IP de cet ordinateur, et le serveur DNS du réseau peut voir quel site est demandé. Vous pouvez désactiver cela dans les réglages.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Cette copie de Garim ne vérifie pas d’elle-même.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Cette copie de Garim ne peut pas se mettre à jour elle-même. Quittez Garim, ouvrez l’image disque de Garim que vous avez téléchargée, faites glisser Garim de celle-ci vers le dossier Applications (en remplaçant celui qui s’y trouve), puis ouvrez-le depuis ce dossier.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Recherche de mises à jour…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = Vous avez la dernière version
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Une nouvelle version est disponible : { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Vérification impossible
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Cette version de Garim est trop ancienne pour lire les informations de mise à jour. Consultez la page des versions.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Versions
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim tient un journal de ce qu’il a fait, avec l’heure et sans aucune image. Si vous signalez un problème, les fichiers de ce dossier seront utiles.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Ouvrir le dossier des journaux

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Installer maintenant
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Une nouvelle version est disponible : { $version }. Garim ne peut pas l’installer sur ce Mac.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Une nouvelle version est disponible : { $version }. Elle pourra être installée une fois Garim Camera activée.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Une nouvelle version est disponible : { $version }. Garim ne peut pas être modifié à son emplacement actuel.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Une nouvelle version est disponible : { $version }. Cette copie de Garim ne peut pas installer de nouvelles versions.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Une nouvelle version est disponible : { $version }. Appuyez sur « Installer maintenant » pour la télécharger et l’installer.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Téléchargement de la nouvelle version : { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = La nouvelle version a été téléchargée : { $version }. Lorsque la fenêtre de Garim est fermée et qu’aucune application n’utilise la caméra, Garim essaie de l’installer.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = La nouvelle version a été téléchargée : { $version }. Appuyez sur « Installer maintenant » pour l’installer.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = La nouvelle version a été téléchargée : { $version }. Appuyez sur « Installer maintenant » pour l’installer. Sinon, à la prochaine ouverture de la fenêtre de Garim, si aucune application n’utilise Garim Camera, Garim vous prévient puis essaie de l’installer.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = La nouvelle version a été téléchargée : { $version }. Elle ne peut pas être installée tant qu’une application utilise la caméra.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Installation : { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Installation impossible : { $version }. Au redémarrage de Garim, Garim réessaiera.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Installation impossible : { $version }. Après un redémarrage de Garim, elle pourra de nouveau être installée.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Installation impossible : { $version }. Téléchargez-la depuis la page des versions.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Impossible de télécharger la nouvelle version : { $version }. Garim réessaiera plus tard.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Impossible de télécharger la nouvelle version : { $version }. Appuyez sur « Installer maintenant » pour réessayer.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Impossible de télécharger la nouvelle version : { $version }. Téléchargez-la depuis la page des versions.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Quitter cet écran arrête l’installation.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim lance le programme d’installation. Windows va vous demander votre accord.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Une application utilise Garim Camera : Garim reste donc ouvert et le programme d’installation s’arrêtera sans installer.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Une application utilise Garim Camera. Fermez-la, puis installez.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = La mise à jour n’a pas pu être installée. Quittez Garim et lancez le programme d’installation depuis la page des versions ; si une application utilise Garim Camera, fermez-la d’abord.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = La mise à jour n’a pas été installée.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim a été mis à jour vers { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = La mise à jour n’a pas pu être installée, car une application utilisait Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = La mise à jour ne s’est pas terminée. Lancez le programme d’installation depuis la page des versions.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = La mise à jour ne s’est pas terminée.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = Installation de { $version } dans un instant.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Ignorer
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Veuillez réinstaller Garim
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = La mise à jour n’a pas pu être terminée. Téléchargez Garim depuis la page des versions et réinstallez-le. Garim se fermera à la fermeture de cette fenêtre.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = La mise à jour a été interrompue
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garim est peut-être encore en place, peut-être pas. Si Garim ne démarre pas, téléchargez-le depuis la page des versions et réinstallez-le. Garim se fermera à la fermeture de cette fenêtre.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Licences open source
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim est publié sous la GNU General Public License, version 3 ou ultérieure, et est fourni sans aucune garantie. Les éléments qu’il inclut conservent leurs propres licences.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim est un logiciel libre : vous pouvez le partager et le modifier selon les termes de la GNU General Public License, version 3 ou toute version ultérieure. Il est fourni sans aucune garantie.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Les éléments listés ci-dessous conservent leurs propres licences. Le texte de la licence de Garim est fourni avec Garim ; la GNU General Public License peut aussi être lue à l’adresse { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Lire la GPL complète
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Ce que contient Garim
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
licences-onnx-runtime-licence = MIT, avec les mentions des éléments qu’il inclut
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC ; MIT pour les icônes issues de Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 ou MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Images d’arrière-plan par défaut
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Générées avec la génération d’images d’OpenAI ; GPL-3.0-or-later, dans la mesure où elles sont soumises au droit d’auteur
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Domaine public
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Les bibliothèques Rust avec lesquelles Garim est construit
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Leurs propres licences

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License

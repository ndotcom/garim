### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Visage couvert
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Visage couvert · { $app }
state-badge-resting = Au repos
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Aperçu en cours
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Fermeture de la caméra
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Caméra non libérée
state-badge-setup-needed = Configuration requise
state-badge-normal-camera = Caméra normale utilisée
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Caméra normale utilisée · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Recherche d’un visage
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Recherche d’un visage · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Arrêté
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Préparation
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Préparation · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Aucune personne à l’image
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Aucune personne à l’image · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Couverture impossible
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Image d’une autre application
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Non connecté
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Vérifiez la caméra
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Aucune caméra
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Vérifiez la caméra
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Visages non couverts
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Visages non couverts · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Votre visage apparaît sans couverture dans { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Aucun visage trouvé, l’image est donc floutée
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Aucun visage trouvé. L’image reste floutée tant que Garim ne peut pas confirmer que son icône est dans la barre d’état système
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Aucun visage trouvé, une image noire est donc envoyée
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Aucun visage trouvé, la dernière image est donc envoyée figée
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Aucun visage trouvé, l’image est donc envoyée telle quelle
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Le masque ne peut pas être placé pour le moment, la dernière image est donc envoyée figée
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = Le visage n’a pas encore de masque, il est donc flouté
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = Le style « Masque » ne peut pas être utilisé, les visages sont donc floutés
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Un visage n’a pas de masque pour le moment, il est donc visible
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Le style de couverture est « Désactivé », mais ce n’est pas appliqué tant que Garim ne peut pas confirmer que son icône est dans la barre d’état système
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = L’arrière-plan se prépare, toute l’image est donc floutée
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = L’arrière-plan se prépare, seule l’image d’arrière-plan est donc envoyée
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = L’arrière-plan se prépare, seule une image unie est donc envoyée
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = L’effet d’arrière-plan ne peut pas fonctionner, toute l’image est donc floutée
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = L’effet d’arrière-plan ne peut pas fonctionner, seule l’image d’arrière-plan est donc envoyée
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = L’effet d’arrière-plan ne peut pas fonctionner, seule une image unie est donc envoyée
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Les images de plus de 15 Mo ne peuvent pas être utilisées
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Les images dont un côté dépasse 4096 pixels ne peuvent pas être utilisées
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Ce fichier ne peut pas être lu comme une image PNG ou JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = Cette image ne contient rien à dessiner
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Votre image n’a pas pu être enregistrée, elle n’est donc pas utilisée
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = La copie de l’image n’a pas pu être supprimée
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Votre image est introuvable. Choisissez-la de nouveau
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Votre image ne couvre pas tout le visage
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Aucun visage trouvé. Avec le réglage actuel, l’image serait envoyée telle quelle
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim s’est arrêté. L’application de visioconférence affiche peut-être encore votre dernière image, avec votre visage non couvert
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Le style de couverture est « Désactivé », les visages sont donc envoyés sans couverture
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Le style de couverture est « Désactivé ». Les visages ne sont pas couverts
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim n’envoie pas de vidéo
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Impossible de couvrir les visages, la caméra a donc été éteinte
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim n’a pas pu se préparer à ouvrir la caméra. Réessayez, ou quittez Garim et rouvrez-le
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Impossible de démarrer la couverture des visages, une image vide est donc envoyée
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Une autre application alimente Garim Camera. Ce n’est pas l’image de Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim ne peut pas envoyer l’image à Garim Camera. Rien n’est envoyé aux applications de visioconférence
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Impossible d’ouvrir la caméra. Une autre application l’utilise peut-être, ou elle a été déconnectée
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = La caméra ne fournit pas d’image que Garim puisse utiliser
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Aucune caméra n’est connectée. Connectez-en une, puis appuyez sur « Réessayer »
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim ne peut pas utiliser le format d’image de cette caméra
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Impossible de démarrer la couverture des visages. La caméra n’a pas été allumée
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim démarre dès que vous autorisez l’accès à la caméra
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = La caméra choisie est introuvable. Connectez-la ou choisissez-en une autre
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim n’a pas pu libérer la caméra. Si vous quittez Garim, la caméra sera libérée
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Choisissez Garim Camera dans les réglages de caméra de votre application de visioconférence
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Cette copie de Garim ne peut pas se mettre à jour elle-même. « Réglages » > « Version » indique la marche à suivre
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = La mise à jour n’a pas été installée. « Réglages » > « Version » indique la marche à suivre
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Fermer le message

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] L’accès à la caméra est désactivé
        [windows] L’accès à la caméra est désactivé
       *[linux] Pas d’autorisation pour ouvrir la caméra
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Activez l’accès à la caméra pour Garim dans Réglages Système. Ensuite, quittez Garim et rouvrez-le
        [windows] Activez l’accès à la caméra pour les applications de bureau dans Paramètres
       *[linux] Vérifiez que votre compte peut utiliser la caméra
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Ouvrir les réglages de la caméra
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Comment changer
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Réessayer
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Choisir une caméra

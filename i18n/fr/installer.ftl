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
installer-no-close-applications = Le programme d’installation de Garim ne ferme pas les autres applications. Relancez-le sans l’option (/CLOSEAPPLICATIONS) ou le fichier de paramètres qui lui demande de les fermer.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim est ouvert. Quittez-le depuis son icône dans la barre d’état système et réessayez.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Applications utilisant Garim Camera : { $names }. Fermez toutes les fenêtres de chacune d’elles et réessayez. Si ce message revient, attendez une minute et réessayez.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Applications utilisant Garim Camera : { $names } et d’autres. Fermez toutes les fenêtres de chacune d’elles et réessayez. Si ce message revient, attendez une minute et réessayez.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Une application d’un autre compte utilise Garim Camera. Déconnectez ce compte, ou fermez son navigateur et ses applications de visioconférence, et réessayez.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim, ou une application qui a utilisé une caméra depuis qu’elle a été ouverte (un navigateur ou une application de visioconférence), est encore ouvert. Fermez toutes ses fenêtres et réessayez. Si ce message revient, attendez une minute et réessayez. Garim peut aussi être en cours d’exécution dans un autre compte.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Une version plus récente de Garim est déjà installée. Désinstallez-la d’abord pour installer cette version.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim s’installe uniquement dans son propre dossier sous Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Le dossier Garim a des autorisations inhabituelles. Supprimez le dossier et relancez l’installation.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Le programme d’installation de Garim nécessite Windows 10 64 bits version 21H2 ou ultérieure sur un processeur Intel ou AMD (x64). Cet ordinateur ne remplit pas cette condition.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Le programme d’installation de Garim pour Arm nécessite Windows 11 sur un processeur Arm (ARM64). Cet ordinateur ne remplit pas cette condition.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Consultez le fichier README si cette version de Garim n’est pas signée.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Vos réglages ont été conservés.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Ouvrez Garim depuis le menu Démarrer.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim a besoin du runtime Microsoft Visual C++, un composant gratuit de Microsoft que cet ordinateur n’a pas encore, ou dont il a une version plus ancienne. Il s’installe une seule fois par ordinateur. Téléchargez-le à l’adresse ci-dessous et installez-le, puis relancez le programme d’installation de Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Télécharger et installer
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Ceci télécharge le runtime Microsoft Visual C++ depuis le site de Microsoft, à l’adresse ci-dessus, et l’installe. C’est un logiciel de Microsoft, soumis aux conditions de Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Téléchargement depuis Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Le programme d’installation de Microsoft est en cours d’exécution...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Le runtime est installé. Appuyez sur « Installer » pour continuer.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Le runtime est installé. Appuyez sur « Installer » pour continuer, et redémarrez Windows avant d’ouvrir Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Une autre installation était en cours, ou le programme d’installation de Microsoft a été fermé. Patientez un instant et appuyez de nouveau sur le bouton.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Le runtime n’a pas pu être téléchargé ou installé. Installez-le vous-même depuis l’adresse ci-dessus, puis appuyez sur « Installer ».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Le runtime n’est pas encore installé. Utilisez le bouton ci-dessus, ou installez-le vous-même depuis l’adresse ci-dessus, puis appuyez sur « Installer ».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Le runtime n’est pas encore installé. Installez-le vous-même depuis l’adresse ci-dessus, puis appuyez sur « Installer ».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim a besoin du runtime Microsoft Visual C++, un composant gratuit de Microsoft que cet ordinateur n’a pas encore, ou dont il a une version plus ancienne. Il s’installe une seule fois par ordinateur.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Ce que fait l’installation
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Lisez ceci avant que quoi que ce soit ne soit installé.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = L’installation place Garim dans son propre dossier sous Program Files et l’ajoute au menu Démarrer, pour tous les utilisateurs de cet ordinateur.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Elle enregistre une caméra nommée Garim Camera pour tous les utilisateurs de cet ordinateur. Les applications qui listent les caméras peuvent alors l’afficher.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Pour retirer tout cela, désinstallez Garim depuis la liste des applications installées de Windows, sous Paramètres > Applications. Le dossier contenant vos réglages de Garim est conservé.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Lorsque les mises à jour automatiques sont activées, comme c’est le cas par défaut, Garim demande à GitHub si une nouvelle version existe, peu après son démarrage puis environ une fois par jour pendant qu’il fonctionne. Il télécharge lui-même une nouvelle version et, après l’avoir annoncé dans sa fenêtre, lance l’installation de cette version. Windows vous demande alors de l’autoriser.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Ces requêtes ne transmettent rien sur vous ou sur cet ordinateur au-delà de ce que transmet toute requête : GitHub voit votre adresse réseau, et un téléchargement montre que cette copie n’est pas la plus récente. Pour désactiver tout cela, ouvrez les réglages de Garim et désactivez Mises à jour automatiques. La déclaration de confidentialité :

### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Hace poco tuve una cita a ciegas con alguien especial —alguien con quien de verdad espero que las cosas salgan bien—. No hace mucho me contó que llevar máscara durante siete horas diarias de clases por videollamada le estaba dañando mucho la piel.
about-readme-2 = No dejaba de pensar en qué podía hacer para ayudar. Como escribir código es prácticamente lo único que se me da bien, decidí construir esto yo mismo. Pensé que quizá las cosas serían un poco más fáciles si en pantalla pareciera que lleva una máscara sin tener que ponérsela de verdad.
about-readme-3 = Como seguramente hay otras personas con el mismo problema, decidí que fuera gratis para todos. En lugar de pagar, si esta herramienta le ayuda aunque sea un poco, dedique un momento a desearnos suerte. ¡Que lo disfrute!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Creado por
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Nombre
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Apodo
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Desarrollo sitios web y aplicaciones, y hago consultoría. Las consultas sobre desarrollo siempre son bienvenidas.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Sitio web
# draft (A4-6): not yet confirmed by the maintainer
about-email = Correo electrónico
# draft (A4-6): not yet confirmed by the maintainer
about-version = Versión

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Comprobar ahora
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Al hacer clic aquí, se pregunta una vez a GitHub si hay una versión más reciente. GitHub y las autoridades de certificación del certificado de GitHub pueden ver la dirección IP de este equipo, y el servidor DNS de la red puede ver qué sitio se consulta.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim pregunta a GitHub aproximadamente una vez al día si hay una versión más reciente. GitHub y las autoridades de certificación del certificado de GitHub pueden ver la dirección IP de este equipo, y el servidor DNS de la red puede ver qué sitio se consulta. Puede desactivarlo en Configuración.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Esta copia de Garim no busca actualizaciones por sí sola.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Esta copia de Garim no puede actualizarse sola. Salga de Garim, abra la imagen de disco de Garim que descargó, arrastre Garim desde ella a la carpeta Aplicaciones (reemplace el que hay allí) y luego ábralo desde allí.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Buscando actualizaciones…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = Tiene la versión más reciente
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Hay una versión nueva disponible: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = No se pudo comprobar
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Esta versión de Garim es demasiado antigua para leer los datos de la actualización. Consulte la página de versiones.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Versiones
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim guarda un registro de lo que hace, con la hora de cada acción y sin imágenes. Si informa de un problema, los archivos de esta carpeta serán de ayuda.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Abrir carpeta de registros

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Instalar ahora
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Hay una versión nueva disponible: { $version }. Garim no puede instalarla en su Mac.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Hay una versión nueva disponible: { $version }. Se podrá instalar cuando Garim Camera esté activada.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Hay una versión nueva disponible: { $version }. Garim no se puede modificar en su ubicación actual.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Hay una versión nueva disponible: { $version }. Esta copia de Garim no puede instalar versiones nuevas.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Hay una versión nueva disponible: { $version }. Haga clic en “Instalar ahora” para descargarla e instalarla.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Descargando la versión nueva: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = La versión nueva está descargada: { $version }. Cuando la ventana de Garim esté cerrada y ninguna aplicación esté usando la cámara, Garim intentará instalarla.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = La versión nueva está descargada: { $version }. Haga clic en “Instalar ahora” para instalarla.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = La versión nueva está descargada: { $version }. Haga clic en “Instalar ahora” para instalarla. Si no, la próxima vez que se abra la ventana de Garim y ninguna aplicación esté usando Garim Camera, Garim lo indicará y luego intentará instalarla.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = La versión nueva está descargada: { $version }. No se puede instalar mientras una aplicación esté usando la cámara.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Instalando: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = No se pudo instalar: { $version }. Cuando se reinicie Garim, Garim volverá a intentarlo.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = No se pudo instalar: { $version }. Después de reiniciar Garim, se podrá volver a instalar.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = No se pudo instalar: { $version }. Descárguela desde la página de versiones.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = No se pudo descargar la versión nueva: { $version }. Garim volverá a intentarlo más tarde.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = No se pudo descargar la versión nueva: { $version }. Haga clic en “Instalar ahora” para volver a intentarlo.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = No se pudo descargar la versión nueva: { $version }. Descárguela desde la página de versiones.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Si sale de esta pantalla, se detendrá la instalación.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim está iniciando el instalador. Windows le pedirá su aprobación.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Una aplicación está usando Garim Camera, así que Garim seguirá abierto y el instalador se detendrá sin instalar.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Una aplicación está usando Garim Camera. Ciérrela y luego instale.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = No se pudo instalar la actualización. Salga de Garim y ejecute el instalador desde la página de versiones; si una aplicación está usando Garim Camera, ciérrela antes.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = La actualización no se instaló.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim se actualizó a { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = No se pudo instalar la actualización porque una aplicación estaba usando Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = La actualización no terminó. Ejecute el instalador desde la página de versiones.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = La actualización no terminó.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = { $version } se instalará en un momento.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Omitir
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Vuelva a instalar Garim
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = No se pudo terminar la actualización. Descargue Garim desde la página de versiones y vuelva a instalarlo. Garim se cerrará al cerrar esta ventana.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = La actualización se interrumpió
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Puede que Garim siga en su sitio o puede que no. Si Garim no se inicia, descárguelo desde la página de versiones y vuelva a instalarlo. Garim se cerrará al cerrar esta ventana.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Licencias de código abierto
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim se publica bajo la GNU General Public License, versión 3 o posterior, y no tiene ninguna garantía. Las partes que incluye conservan sus propias licencias.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim es software libre: puede compartirlo y modificarlo según la GNU General Public License, versión 3 o cualquier versión posterior. No tiene ninguna garantía.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Las partes indicadas abajo conservan sus propias licencias. El texto de la licencia de Garim se incluye con Garim; la GNU General Public License también puede leerse en { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Leer la GPL completa
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Qué incluye Garim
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
licences-onnx-runtime-licence = MIT, con los avisos de las partes que incluye
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT para los iconos procedentes de Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 o MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Imágenes de fondo predeterminadas
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Generadas con la generación de imágenes de OpenAI; GPL-3.0-or-later, en la medida en que estén sujetas a derechos de autor
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Dominio público
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Las bibliotecas de Rust con las que se construye Garim
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Sus propias licencias

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License

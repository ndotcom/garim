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
installer-no-close-applications = El instalador de Garim no cierra otras aplicaciones. Vuelva a ejecutarlo sin la opción (/CLOSEAPPLICATIONS) o el archivo de configuración que le indica cerrarlas.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim está abierto. Ciérrelo desde su icono de la bandeja del sistema y vuelva a intentarlo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Aplicaciones que usan Garim Camera: { $names }. Cierre todas las ventanas de cada una y vuelva a intentarlo. Si este mensaje vuelve a aparecer, espere un minuto y vuelva a intentarlo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Aplicaciones que usan Garim Camera: { $names } y otras. Cierre todas las ventanas de cada una y vuelva a intentarlo. Si este mensaje vuelve a aparecer, espere un minuto y vuelva a intentarlo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Una aplicación de otra cuenta está usando Garim Camera. Cierre la sesión de esa cuenta, o cierre su navegador y sus aplicaciones de reuniones, y vuelva a intentarlo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim sigue abierto, o sigue abierta una aplicación que ha usado una cámara desde que se abrió (un navegador o una aplicación de reuniones). Cierre todas sus ventanas y vuelva a intentarlo. Si este mensaje vuelve a aparecer, espere un minuto y vuelva a intentarlo. Puede que Garim también se esté ejecutando en otra cuenta.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Ya hay instalada una versión más reciente de Garim. Desinstálela primero para instalar esta versión.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim solo se puede instalar en su propia carpeta dentro de Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = La carpeta de Garim tiene permisos inusuales. Elimine la carpeta y vuelva a ejecutar el instalador.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = El instalador de Garim necesita Windows 10 de 64 bits, versión 21H2 o posterior, en un procesador Intel o AMD (x64). Este equipo no cumple ese requisito.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = El instalador de Garim para Arm necesita Windows 11 en un procesador Arm (ARM64). Este equipo no cumple ese requisito.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Consulte el archivo README si esta versión de Garim no está firmada.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Se conservó su configuración.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Abra Garim desde el menú Inicio.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim necesita el runtime de Microsoft Visual C++, un componente gratuito de Microsoft que este equipo aún no tiene o del que tiene una versión anterior. Se instala una vez por equipo. Descárguelo desde la dirección de abajo e instálelo; luego vuelva a ejecutar el instalador de Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Descargar e instalar
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Esto descarga el runtime de Microsoft Visual C++ desde Microsoft, en la dirección de arriba, y lo instala. Es software de Microsoft y se rige por las condiciones de Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Descargando desde Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = El instalador de Microsoft se está ejecutando...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = El runtime está instalado. Haga clic en Instalar para continuar.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = El runtime está instalado. Haga clic en Instalar para continuar y reinicie Windows antes de abrir Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Había otra instalación en curso, o se cerró el instalador de Microsoft. Espere un momento y vuelva a hacer clic en el botón.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = No se pudo descargar ni instalar el runtime. Instálelo usted mismo desde la dirección de arriba y luego haga clic en Instalar.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = El runtime aún no está instalado. Use el botón de arriba, o instálelo usted mismo desde la dirección de arriba, y luego haga clic en Instalar.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = El runtime aún no está instalado. Instálelo usted mismo desde la dirección de arriba y luego haga clic en Instalar.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim necesita el runtime de Microsoft Visual C++, un componente gratuito de Microsoft que este equipo aún no tiene o del que tiene una versión anterior. Se instala una vez por equipo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Qué hace el instalador
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Lea esto antes de que se instale nada.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = El instalador instala Garim en su propia carpeta dentro de Program Files y lo añade al menú Inicio, para todos los usuarios de este equipo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Registra una cámara llamada Garim Camera para todos los usuarios de este equipo. Así, las aplicaciones que muestran una lista de cámaras pueden mostrarla.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Para quitar todo esto, desinstale Garim desde la lista de aplicaciones instaladas de Windows, en Configuración > Aplicaciones. La carpeta con su configuración de Garim se conserva.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Con las actualizaciones automáticas activadas, que es como vienen de inicio, Garim pregunta a GitHub si hay una versión más reciente, poco después de iniciarse y aproximadamente una vez al día mientras se ejecuta. Descarga por sí solo la versión más reciente y, después de indicarlo en su ventana, inicia el instalador de esa versión. Entonces Windows le pide que lo permita.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Estas solicitudes no llevan nada sobre usted ni sobre este equipo más allá de lo que lleva cualquier solicitud: GitHub ve su dirección de red, y una descarga muestra que esta copia no es la más reciente. Para desactivar todo esto, abra Configuración en Garim y desactive Actualizaciones automáticas. La declaración de privacidad:

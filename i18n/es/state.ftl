### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Cara cubierta
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Cara cubierta · { $app }
state-badge-resting = En reposo
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Mostrando vista previa
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Cerrando la cámara
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Cámara no liberada
state-badge-setup-needed = Falta configurar
state-badge-normal-camera = Cámara normal en uso
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Cámara normal en uso · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Buscando una cara
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Buscando una cara · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Detenido
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Preparando
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Preparando · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = No hay nadie
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = No hay nadie · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = No se puede cubrir
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Imagen de otra aplicación
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Sin conexión
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Revise la cámara
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Sin cámara
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Revise la cámara
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Sin cubrir
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Sin cubrir · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Su cara se ve sin cubrir en { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = No se encuentra ninguna cara, así que la imagen se desenfoca
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = No se encuentra ninguna cara. La imagen sigue desenfocada mientras Garim no pueda confirmar que su icono está en la bandeja del sistema
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = No se encuentra ninguna cara, así que se envía una imagen negra
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = No se encuentra ninguna cara, así que la última imagen se envía congelada
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = No se encuentra ninguna cara, así que la imagen sale tal cual
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Ahora no se puede aplicar la máscara, así que la última imagen se envía congelada
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = La cara aún no tiene máscara, así que se desenfoca
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = No se puede usar “Máscara”, así que las caras se desenfocan
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Ahora mismo una cara no tiene máscara, así que se ve
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = La forma de cubrir es “Ninguna”, pero no se aplica mientras Garim no pueda confirmar que su icono está en la bandeja del sistema
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = El fondo se está preparando, así que toda la imagen se desenfoca
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = El fondo se está preparando, así que solo se envía la imagen de fondo
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = El fondo se está preparando, así que solo se envía una imagen de un solo color
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = El efecto de fondo no puede funcionar, así que toda la imagen se desenfoca
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = El efecto de fondo no puede funcionar, así que solo se envía la imagen de fondo
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = El efecto de fondo no puede funcionar, así que solo se envía una imagen de un solo color
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = No se pueden usar imágenes de más de 15 MB
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = No se pueden usar imágenes con algún lado de más de 4096 píxeles
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Este archivo no se puede leer como imagen PNG o JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = En esta imagen no hay nada que dibujar
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = No se pudo guardar su imagen, así que no se usa
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = No se pudo eliminar la copia de la imagen
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = No se encuentra su imagen. Vuelva a elegirla
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Su imagen no cubre toda la cara
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = No se encuentra ninguna cara. Con la opción actual, la imagen saldría tal cual
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim se detuvo. Puede que la aplicación de reuniones siga mostrando la última imagen que recibió, con su cara sin cubrir
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = La forma de cubrir es “Ninguna”, así que las caras se envían sin cubrir
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = La forma de cubrir es “Ninguna”. Las caras no se cubren
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim no está enviando ninguna imagen
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = No se pudieron cubrir las caras, así que Garim apagó la cámara
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim no pudo prepararse para abrir la cámara. Vuelva a intentarlo, o salga de Garim y vuelva a abrirlo
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = No se pudo empezar a cubrir caras, así que se envía una imagen vacía
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Otra aplicación está enviando imágenes a Garim Camera. Esta no es la imagen de Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim no puede enviar la imagen a Garim Camera. No sale nada hacia las aplicaciones de reuniones
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = No se puede abrir la cámara. Puede que otra aplicación la esté usando o que se haya desconectado
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = La cámara no da una imagen que Garim pueda usar
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = No hay ninguna cámara conectada. Conecte una y haga clic en “Reintentar”
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim no puede usar el formato de imagen de esta cámara
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = No se pudo empezar a cubrir caras. Garim no encendió la cámara
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim empieza en cuanto usted permita el acceso a la cámara
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = No se encuentra la cámara elegida. Conéctela o elija otra
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim no pudo liberar la cámara. Si sale de Garim, la cámara quedará liberada
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Elija Garim Camera en la configuración de cámara de su aplicación de reuniones
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Esta copia de Garim no puede actualizarse sola. En “Configuración” > “Versión” se indica qué hacer
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = La actualización no se instaló. En “Configuración” > “Versión” se indica qué hacer
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Cerrar mensaje

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] El acceso a la cámara está desactivado
        [windows] El acceso a la cámara está desactivado
       *[linux] No hay permiso para abrir la cámara
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Active el acceso a la cámara para Garim en Ajustes del Sistema. Luego salga de Garim y vuelva a abrirlo
        [windows] Active el acceso a la cámara de las aplicaciones de escritorio en Configuración
       *[linux] Compruebe que su cuenta puede usar la cámara
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Abrir configuración de cámara
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Cómo cambiar
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Reintentar
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Elegir cámara

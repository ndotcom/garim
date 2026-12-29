### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Configuración
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Cámara
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Cámara predeterminada
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Cámara predeterminada ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · no conectada
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Cámara sin nombre
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = La cámara en uso cambia cuando la aplicación de videollamadas se desconecta.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Si no se encuentra ninguna cara
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Desenfocar toda la imagen
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Apagar la imagen
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Congelar la última escena
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Mostrar tal cual
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = No se usa mientras la forma de cubrir sea “Ninguna”
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Si no se encuentra ninguna cara, toda la imagen se desenfoca intensamente.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Si no se encuentra ninguna cara, toda la imagen se vuelve negra.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Si la cara no se puede cubrir, por ejemplo de perfil, la imagen se detiene en la última escena cubierta.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Aunque no se encuentre ninguna cara, la imagen sale tal cual, sin cubrir.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = ¿Mostrar la imagen tal cual si no se encuentra ninguna cara?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Mientras no se encuentre ninguna cara, la imagen llega sin cubrir, tal cual, a la aplicación de reuniones.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Mientras la ventana de Garim esté minimizada o cerrada (con Garim en la bandeja del sistema), o muestre Configuración, Ayuda o una pantalla abierta desde Configuración, esta opción no se usa: al poco tiempo se usa “Desenfocar toda la imagen” en su lugar.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Mantenerla cubierta
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Mostrar tal cual
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Área cubierta
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Amplia
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Ajustada
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Muy amplia
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Usar el idioma del sistema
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
settings-language-note = Se aplica la próxima vez que se abra Garim.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Actualizaciones automáticas
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Activadas
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Desactivadas
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim descarga las versiones nuevas por sí solo. Cuando usted abra su ventana, se lo indicará y luego pedirá a Windows que las instale.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = La historia de Garim

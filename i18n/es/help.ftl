### Machine-made translation, not read by a native speaker. Corrections are welcome.

# Help (docs/ui-spec.md section 2, item 5): one page of question rows,
# each a title that opens to its paragraphs. One message per identifier in
# `window::help_view::HELP_IDS`. English is the source and the fallback
# language. Quoted Settings labels must stay equal to their Settings
# strings.

# draft (help): not yet confirmed by the maintainer
help-title = Ayuda
# draft (help): not yet confirmed by the maintainer
help-choose-title = Elegir Garim Camera
# draft (help): not yet confirmed by the maintainer
help-choose-1 = Elija Garim Camera en la configuración de cámara de su aplicación de reuniones.
# draft (help): not yet confirmed by the maintainer
help-choose-2 = En una reunión en el navegador, elija Garim Camera cuando el sitio o el navegador le pregunte qué cámara usar.
# draft (help): not yet confirmed by the maintainer
help-missing-title = Garim Camera no aparece en la lista
# draft (help): not yet confirmed by the maintainer
help-missing-1 = Cierre por completo la aplicación de reuniones y vuelva a abrirla.
# The next two are shown on macOS only.
# draft (help): not yet confirmed by the maintainer
help-missing-2 = Si sigue sin aparecer, salga de Garim y vuelva a abrirlo. En macOS 15 y posteriores, antes de hacerlo, desactive Garim Camera en Ajustes del Sistema y vuelva a activarla. Mientras está desactivada, ninguna aplicación puede usar Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-missing-3 = Si eso no ayuda, reinicie su Mac. Si sigue sin solucionarse, elimine Garim Camera en Ajustes del Sistema, reinicie su Mac y luego abra Garim para volver a instalar Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-grey-title = Los demás solo ven una imagen gris
# draft (help): not yet confirmed by the maintainer
help-grey-1 = Cuando Garim no tiene ninguna imagen que pueda enviar, Garim Camera envía una gris.
# draft (help): not yet confirmed by the maintainer
help-grey-2 = Compruebe que Garim se está ejecutando; luego abra su ventana y lea el estado que muestra.
# draft (help): not yet confirmed by the maintainer
help-blurred-title = Toda la imagen está desenfocada
# draft (help): not yet confirmed by the maintainer
help-blurred-1 = Si toda la imagen está desenfocada, Garim no encontró su cara. Mire hacia la pantalla e ilumine su cara.
# draft (help): not yet confirmed by the maintainer
help-blurred-2 = Lo que se muestra cuando no se encuentra ninguna cara se puede cambiar en Configuración, en “Si no se encuentra ninguna cara”.
# draft (help): not yet confirmed by the maintainer
help-mask-blur-title = Una cara se ve desenfocada o sin máscara, o la imagen se detiene un momento
# draft (help): not yet confirmed by the maintainer
help-mask-blur-1 = Con “Máscara”, cuando la cámara se inicia, Garim desenfoca las caras hasta que puede aplicar la primera máscara. Después ya no desenfoca nada: una cara a la que no puede aplicar una máscara (alguien que acaba de entrar en la imagen, una tercera persona, una cara demasiado girada) se ve sin ella. Si ya no se puede confiar en una máscara, Garim puede enviar primero una imagen anterior durante unos segundos.
# draft (help): not yet confirmed by the maintainer
help-mask-blur-2 = Si las máscaras no se pueden usar en absoluto, las caras siguen desenfocadas. Elija otra forma de cubrir y luego otra vez “Máscara”, y Garim volverá a intentarlo. Mientras la ventana de Garim está cerrada, nada en la pantalla se lo indica.
# draft (help): not yet confirmed by the maintainer
help-bare-title = Mi cara se ve tal cual
# draft (help): not yet confirmed by the maintainer
help-bare-1 = Puede que la aplicación de reuniones esté usando una cámara distinta de Garim Camera. Revise la configuración de cámara de esa aplicación.
# draft (help): not yet confirmed by the maintainer
help-bare-2 = Si en Configuración está elegido “Mostrar tal cual”, la imagen sale sin cubrir mientras no se encuentre ninguna cara.
# draft (help): not yet confirmed by the maintainer
help-bare-off = Si se eligió “Ninguna” como forma de cubrir, la imagen sale con las caras sin cubrir.
# draft (help): not yet confirmed by the maintainer
help-bare-windows = Mientras la ventana de Garim esté minimizada o cerrada (con Garim en la bandeja del sistema), o muestre Configuración, Ayuda o una pantalla abierta desde Configuración, no se usan “Mostrar tal cual” ni “Ninguna”. Al poco tiempo, en lugar de “Ninguna”, las caras se cubren, y en lugar de “Mostrar tal cual” se usa “Desenfocar toda la imagen”.
# draft (help): not yet confirmed by the maintainer
help-bare-later = Cuando ya hay una cara cubierta, una cara nueva que aparece (alguien que entra en la imagen, o su propia cara tras un movimiento rápido) puede quedar sin cubrir un momento, hasta que Garim la encuentre de forma estable. Una cara que Garim solo encuentra de vez en cuando puede quedar sin cubrir. Mientras tanto, Garim sigue indicando que las caras están cubiertas.
# draft (help): not yet confirmed by the maintainer
help-show-title = Mostrar mi cara a propósito
# draft (help): not yet confirmed by the maintainer
help-show-1 = Elija su cámara habitual en la aplicación de reuniones.
# draft (help): not yet confirmed by the maintainer
help-show-off = O elija “Ninguna” como forma de cubrir: las caras quedan sin cubrir hasta que vuelva a elegir una forma de cubrir o reinicie Garim.
# draft (help): not yet confirmed by the maintainer
help-stop-title = Dejar de enviar la imagen
# draft (help): not yet confirmed by the maintainer
help-stop-1 = Use el botón de la propia aplicación de reuniones para detener la cámara.
# draft (help): not yet confirmed by the maintainer
help-exam-title = Aplicaciones de exámenes y de supervisión
# draft (help): not yet confirmed by the maintainer
help-exam-1 = Las aplicaciones de exámenes y de supervisión pueden rechazar las cámaras virtuales y considerar su uso una infracción de sus normas. Garim no garantiza que funcione con ese tipo de aplicaciones.

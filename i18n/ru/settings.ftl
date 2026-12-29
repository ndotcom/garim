### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Настройки
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Камера
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Камера по умолчанию
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Камера по умолчанию ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · не подключена
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Камера без имени
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = Используемая камера сменится после того, как видеоприложение отключится.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Если лицо не найдено
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Размывать все изображение
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Выключать видео
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Останавливать на последнем кадре
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Показывать как есть
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Не действует, пока эффект для лица — «Нет»
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Если лицо не найдено, все изображение сильно размывается.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Если лицо не найдено, все изображение становится черным.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Если лицо нельзя прикрыть, например при сильном повороте вбок, замирает последний прикрытый кадр.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Даже если лицо не найдено, изображение отправляется как есть, с неприкрытым лицом.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Показывать изображение как есть, если лицо не найдено?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Пока лицо не найдено, изображение с неприкрытым лицом отправляется в приложение для видеоконференций как есть.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Пока окно Garim свернуто, закрыто (Garim при этом продолжает работать в области уведомлений) или показывает настройки, справку либо экран, открытый из настроек, эта настройка не действует: через короткое время ее заменяет «Размывать все изображение».
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Оставить лицо прикрытым
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Показывать как есть
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Прикрываемая область
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = С запасом
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Плотно
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = С большим запасом
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Язык системы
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
settings-language-note = Изменится при следующем запуске Garim.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Автоматические обновления
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Вкл.
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Выкл.
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim сам скачивает новые версии. Когда вы откроете его окно, он предупредит вас, а затем попросит Windows установить их.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = История создания Garim

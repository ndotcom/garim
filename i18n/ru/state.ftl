### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Лицо прикрыто
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Лицо прикрыто · { $app }
state-badge-resting = Ожидание
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Идет предпросмотр
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Закрытие камеры
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Камера не освобождена
state-badge-setup-needed = Нужна настройка
state-badge-normal-camera = Используется обычная камера
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Используется обычная камера · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Поиск лица
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Поиск лица · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Остановлено
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Подготовка
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Подготовка · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Никого в кадре
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Никого в кадре · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Не удается прикрыть
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Изображение другого приложения
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Не подключено
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Проверьте камеру
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Нет камеры
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Проверьте камеру
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Лица не прикрываются
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Лица не прикрываются · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = В приложении { $app } ваше лицо ничем не прикрыто
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Лицо не найдено, поэтому изображение размыто
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Лицо не найдено. Изображение остается размытым, пока у Garim нет подтверждения, что его значок есть в области уведомлений
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Лицо не найдено, поэтому отправляется черное изображение
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Лицо не найдено, поэтому последнее изображение отправляется как стоп-кадр
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Лицо не найдено, поэтому изображение отправляется как есть
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Сейчас не удается наложить маску, поэтому последнее изображение отправляется как стоп-кадр
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = На лицо еще не наложена маска, поэтому оно размыто
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = Эффект «Маска» нельзя использовать, поэтому лица размыты
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Сейчас на лицо не наложена маска, поэтому его видно
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Эффект для лица — «Нет», но это не действует, пока у Garim нет подтверждения, что его значок есть в области уведомлений
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = Фон подготавливается, поэтому все изображение размыто
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = Фон подготавливается, поэтому отправляется только фоновое изображение
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = Фон подготавливается, поэтому отправляется только однотонное изображение
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = Эффект фона не может работать, поэтому все изображение размыто
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = Эффект фона не может работать, поэтому отправляется только фоновое изображение
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = Эффект фона не может работать, поэтому отправляется только однотонное изображение
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Нельзя использовать картинки больше 15 МБ
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Нельзя использовать картинки, у которых одна сторона длиннее 4096 пикселей
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Этот файл не удается прочитать как картинку PNG или JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = На этой картинке нет ничего, что можно было бы показать
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Не удалось сохранить вашу картинку, поэтому она не используется
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Не удалось удалить копию картинки
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Ваша картинка не найдена. Выберите ее снова
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Ваша картинка прикрывает лицо не полностью
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Лицо не найдено. При текущей настройке изображение отправлялось бы как есть
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim остановился. Приложение для видеоконференций может все еще показывать ваше последнее изображение с неприкрытым лицом
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Эффект для лица — «Нет», поэтому лица отправляются неприкрытыми
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Эффект для лица — «Нет». Лица не прикрываются
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim не отправляет видео
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Не удалось прикрыть лица, поэтому камера выключена
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim не удалось подготовиться к открытию камеры. Повторите попытку или завершите Garim и откройте его снова
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Не удалось начать прикрывать лица, поэтому отправляется пустое изображение
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Другое приложение отправляет изображение в Garim Camera. Это не изображение Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim не может отправить изображение в Garim Camera. В приложения для видеоконференций ничего не отправляется
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Не удается открыть камеру. Возможно, ее использует другое приложение или она отключена
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = Камера не дает изображения, которое Garim может использовать
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Камера не подключена. Подключите камеру и нажмите «Повторить»
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim не может использовать формат изображения этой камеры
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Не удалось начать прикрывать лица. Камера не включалась
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim запустится, как только вы разрешите доступ к камере
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = Выбранная камера не найдена. Подключите ее или выберите другую
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim не смог освободить камеру. Если завершить Garim, камера освободится
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Выберите Garim Camera в настройках камеры приложения для видеоконференций
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Эта копия Garim не может обновиться сама. Что делать — см. «Настройки» > «Версия»
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = Обновление не установлено. Что делать — см. «Настройки» > «Версия»
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Закрыть сообщение

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Доступ к камере выключен
        [windows] Доступ к камере выключен
       *[linux] Нет разрешения открывать камеру
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Включите доступ к камере для Garim в Системных настройках. Затем завершите Garim и откройте его снова
        [windows] Включите в Параметрах доступ к камере для классических приложений
       *[linux] Проверьте, может ли ваша учетная запись использовать камеру
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Открыть настройки камеры
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Как переключиться
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Повторить
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Выбрать камеру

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
installer-no-close-applications = Программа установки Garim не закрывает другие приложения. Запустите ее снова без параметра (/CLOSEAPPLICATIONS) или файла настроек, который требует их закрыть.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim открыт. Завершите его через значок в области уведомлений и повторите попытку.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Приложения, использующие Garim Camera: { $names }. Закройте все окна каждого из них и повторите попытку. Если это сообщение появится снова, подождите минуту и повторите попытку.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Приложения, использующие Garim Camera: { $names } и другие. Закройте все окна каждого из них и повторите попытку. Если это сообщение появится снова, подождите минуту и повторите попытку.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Приложение в другой учетной записи использует Garim Camera. Выйдите из этой учетной записи или закройте в ней браузер и приложения для видеоконференций, затем повторите попытку.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Еще открыт Garim или приложение (браузер или приложение для видеоконференций), которое с момента своего запуска использовало камеру. Закройте все его окна и повторите попытку. Если это сообщение появится снова, подождите минуту и повторите попытку. Garim также может работать в другой учетной записи.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Уже установлена более новая версия Garim. Чтобы установить эту версию, сначала удалите установленную.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim устанавливается только в собственную папку в Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = У папки Garim необычные разрешения. Удалите папку и снова запустите программу установки.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Программе установки Garim нужна 64-разрядная Windows 10 версии 21H2 или новее на процессоре Intel или AMD (x64). Этот компьютер не соответствует этим требованиям.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Программе установки Garim для Arm нужна Windows 11 на процессоре Arm (ARM64). Этот компьютер не соответствует этим требованиям.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Если эта версия Garim не подписана, см. файл README.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Ваши настройки сохранены.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Откройте Garim из меню «Пуск».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Для работы Garim нужна среда выполнения Microsoft Visual C++ — бесплатный компонент Microsoft, которого на этом компьютере еще нет или есть только более старая версия. Она устанавливается один раз на компьютер. Скачайте ее по адресу ниже и установите, затем снова запустите программу установки Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Скачать и установить
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Среда выполнения Microsoft Visual C++ будет скачана с сайта Microsoft по адресу выше и установлена. Это программное обеспечение Microsoft, на него распространяются условия Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Скачивание с сайта Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Работает программа установки Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Среда выполнения установлена. Нажмите «Установить», чтобы продолжить.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Среда выполнения установлена. Нажмите «Установить», чтобы продолжить, и перезагрузите Windows, прежде чем открывать Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Выполнялась другая установка, или программа установки Microsoft была закрыта. Подождите немного и снова нажмите кнопку.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Не удалось скачать или установить среду выполнения. Установите ее самостоятельно по адресу выше, затем нажмите «Установить».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Среда выполнения еще не установлена. Воспользуйтесь кнопкой выше или установите ее самостоятельно по адресу выше, затем нажмите «Установить».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Среда выполнения еще не установлена. Установите ее самостоятельно по адресу выше, затем нажмите «Установить».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Для работы Garim нужна среда выполнения Microsoft Visual C++ — бесплатный компонент Microsoft, которого на этом компьютере еще нет или есть только более старая версия. Она устанавливается один раз на компьютер.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Что делает программа установки
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Прочитайте это, прежде чем что-либо будет установлено.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = Программа установки устанавливает Garim в собственную папку в Program Files и добавляет его в меню Пуск для всех пользователей этого компьютера.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Она регистрирует камеру с именем Garim Camera для всех пользователей этого компьютера. После этого приложения, которые выводят список камер, смогут показывать ее в этом списке.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Чтобы удалить все это, удалите Garim из списка установленных приложений Windows в разделе Параметры > Приложения. Папка с вашими настройками Garim сохранится.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Когда автоматические обновления включены (по умолчанию они включены), Garim спрашивает GitHub, есть ли новая версия, вскоре после запуска и затем примерно раз в день, пока работает. Новую версию он скачивает сам и, сообщив об этом в своем окне, запускает программу установки этой версии. Затем Windows попросит вас это разрешить.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Эти запросы не передают о вас или об этом компьютере ничего сверх того, что передает любой запрос: GitHub видит ваш сетевой адрес, а скачивание показывает, что эта копия не самая новая. Чтобы выключить все это, откройте настройки в Garim и выключите автоматические обновления. Политика конфиденциальности:

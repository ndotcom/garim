### Machine-made translation, not read by a native speaker. Corrections are welcome.

# Help (docs/ui-spec.md section 2, item 5): one page of question rows,
# each a title that opens to its paragraphs. One message per identifier in
# `window::help_view::HELP_IDS`. English is the source and the fallback
# language. Quoted Settings labels must stay equal to their Settings
# strings.

# draft (help): not yet confirmed by the maintainer
help-title = Справка
# draft (help): not yet confirmed by the maintainer
help-choose-title = Как выбрать Garim Camera
# draft (help): not yet confirmed by the maintainer
help-choose-1 = Выберите Garim Camera в настройках камеры приложения для видеоконференций.
# draft (help): not yet confirmed by the maintainer
help-choose-2 = Если встреча проходит в браузере, выберите Garim Camera, когда сайт или браузер спросит, какую камеру использовать.
# draft (help): not yet confirmed by the maintainer
help-missing-title = Garim Camera нет в списке
# draft (help): not yet confirmed by the maintainer
help-missing-1 = Полностью завершите приложение для видеоконференций и откройте его снова.
# The next two are shown on macOS only.
# draft (help): not yet confirmed by the maintainer
help-missing-2 = Если ее все еще нет, завершите Garim и откройте его снова. В macOS 15 и новее сначала выключите и снова включите Garim Camera в Системных настройках. Пока она выключена, ни одно приложение не может использовать Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-missing-3 = Если это не помогло, перезагрузите Mac. Если проблема все еще не решена, удалите Garim Camera в Системных настройках, перезагрузите Mac, а затем откройте Garim, чтобы снова установить Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-grey-title = Другие видят только серое изображение
# draft (help): not yet confirmed by the maintainer
help-grey-1 = Когда у Garim нет изображения, которое можно отправить, Garim Camera отправляет серое.
# draft (help): not yet confirmed by the maintainer
help-grey-2 = Проверьте, что Garim запущен, затем откройте его окно и посмотрите, какое состояние в нем показано.
# draft (help): not yet confirmed by the maintainer
help-blurred-title = Все изображение размыто
# draft (help): not yet confirmed by the maintainer
help-blurred-1 = Если все изображение размыто, Garim не нашел ваше лицо. Повернитесь лицом к экрану и осветите лицо.
# draft (help): not yet confirmed by the maintainer
help-blurred-2 = Что показывать, когда лицо не найдено, можно изменить в настройках, в разделе «Если лицо не найдено».
# draft (help): not yet confirmed by the maintainer
help-mask-blur-title = Лицо размыто или видно без маски, или изображение на мгновение замирает
# draft (help): not yet confirmed by the maintainer
help-mask-blur-1 = При эффекте «Маска» после запуска камеры Garim размывает лица, пока не сможет наложить первую маску. После этого он больше не размывает лица: лицо, на которое он не может наложить маску (человек, который только что появился в кадре, третий человек, слишком сильно повернутое лицо), видно без маски. Если на маску больше нельзя положиться, Garim может сначала в течение нескольких секунд отправлять более раннее изображение.
# draft (help): not yet confirmed by the maintainer
help-mask-blur-2 = Если маски вообще нельзя использовать, лица остаются размытыми. Выберите другой эффект для лица, а затем снова «Маска» — и Garim попробует еще раз. Пока окно Garim закрыто, ничто на экране не сообщает вам, что маски нельзя использовать.
# draft (help): not yet confirmed by the maintainer
help-bare-title = Мое лицо видно как есть
# draft (help): not yet confirmed by the maintainer
help-bare-1 = Возможно, приложение для видеоконференций использует не Garim Camera, а другую камеру. Проверьте его настройки камеры.
# draft (help): not yet confirmed by the maintainer
help-bare-2 = Если в настройках выбрано «Показывать как есть», то, пока лицо не найдено, изображение отправляется с неприкрытым лицом.
# draft (help): not yet confirmed by the maintainer
help-bare-off = Если эффект для лица — «Нет», изображение отправляется и ни одно лицо в нем не прикрыто.
# draft (help): not yet confirmed by the maintainer
help-bare-windows = Пока окно Garim свернуто, закрыто (Garim при этом продолжает работать в области уведомлений) или показывает настройки, справку либо экран, открытый из настроек, варианты «Показывать как есть» и «Нет» не действуют. В этом случае через короткое время лица прикрываются, даже если выбрано «Нет», а «Показывать как есть» заменяется на «Размывать все изображение».
# draft (help): not yet confirmed by the maintainer
help-bare-later = Когда одно лицо уже прикрыто, новое появившееся лицо (человек, вошедший в кадр, или ваше собственное лицо после резкого движения) может ненадолго остаться неприкрытым, пока Garim не начнет стабильно его находить. Лицо, которое Garim находит лишь время от времени, может оставаться неприкрытым. При этом Garim продолжает показывать, что лица прикрыты.
# draft (help): not yet confirmed by the maintainer
help-show-title = Как показать лицо намеренно
# draft (help): not yet confirmed by the maintainer
help-show-1 = Выберите в приложении для видеоконференций свою обычную камеру.
# draft (help): not yet confirmed by the maintainer
help-show-off = Или выберите эффект для лица «Нет»: лица останутся неприкрытыми, пока вы снова не выберете эффект или не перезапустите Garim.
# draft (help): not yet confirmed by the maintainer
help-stop-title = Как остановить видео
# draft (help): not yet confirmed by the maintainer
help-stop-1 = Используйте кнопку остановки видео в самом приложении для видеоконференций.
# draft (help): not yet confirmed by the maintainer
help-exam-title = Приложения для экзаменов и прокторинга
# draft (help): not yet confirmed by the maintainer
help-exam-1 = Приложения для экзаменов и прокторинга могут не принимать виртуальные камеры и считать их использование нарушением правил. Garim не гарантирует работу с такими приложениями.

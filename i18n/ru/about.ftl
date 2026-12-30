### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Недавно я сходил на свидание вслепую с особенным человеком — с девушкой, с которой мне очень хочется, чтобы у нас все сложилось. Не так давно она рассказала, что каждый день по семь часов видеозанятий носит маску и от этого у нее сильно страдает кожа.
about-readme-2 = Я все думал, чем могу помочь. Писать код — пожалуй, единственное, что я умею хорошо, поэтому решил сделать такую программу сам. Мне показалось, что станет хоть немного легче, если на экране вы будете выглядеть как в маске, не надевая ее на самом деле.
about-readme-3 = Наверняка с той же проблемой сталкиваются и другие, поэтому я решил сделать программу бесплатной для всех. Вместо платы — если она хоть немного вам помогла, пожалуйста, пожелайте нам удачи. Приятного пользования!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Автор
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Имя
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Никнейм
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Я делаю сайты и приложения, а также консультирую. Всегда рад запросам на разработку.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Сайт
# draft (A4-6): not yet confirmed by the maintainer
about-email = Эл. почта
# draft (A4-6): not yet confirmed by the maintainer
about-version = Версия

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Проверить сейчас
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = При нажатии на эту кнопку Garim один раз спрашивает GitHub, есть ли новая версия. GitHub и центры сертификации, подтверждающие его сертификат, могут видеть IP-адрес этого компьютера, а DNS-сервер сети может видеть, о каком сайте идет запрос.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim примерно раз в день спрашивает GitHub, есть ли новая версия. GitHub и центры сертификации, подтверждающие его сертификат, могут видеть IP-адрес этого компьютера, а DNS-сервер сети может видеть, о каком сайте идет запрос. Это можно выключить в настройках.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Эта копия Garim не проверяет обновления сама.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Эта копия Garim не может обновиться сама. Завершите Garim, откройте скачанный образ диска Garim, перетащите из него Garim в папку Программы (заменив копию, которая уже там есть) и откройте его оттуда.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Проверка обновлений…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = У вас последняя версия
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Доступна новая версия: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Не удалось проверить
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Эта версия Garim слишком старая, чтобы прочитать сведения об обновлении. Откройте страницу выпусков.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Выпуски
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim записывает в журнал, что он делал, с указанием времени и без изображений. Если вы сообщаете о проблеме, файлы из этой папки пригодятся.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Открыть папку журналов

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Установить сейчас
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Доступна новая версия: { $version }. Garim не может установить ее на этом Mac.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Доступна новая версия: { $version }. Ее можно будет установить, когда Garim Camera будет включена.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Доступна новая версия: { $version }. Garim нельзя изменить там, где он находится.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Доступна новая версия: { $version }. Эта копия Garim не может устанавливать новые версии.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Доступна новая версия: { $version }. Нажмите «Установить сейчас», чтобы скачать и установить ее.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Скачивание новой версии: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = Новая версия уже скачана: { $version }. Когда окно Garim закрыто и ни одно приложение не использует камеру, Garim попытается ее установить.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = Новая версия уже скачана: { $version }. Нажмите «Установить сейчас», чтобы установить ее.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = Новая версия уже скачана: { $version }. Нажмите «Установить сейчас», чтобы установить ее. Иначе, когда окно Garim откроется в следующий раз и ни одно приложение не будет использовать Garim Camera, Garim предупредит вас и попытается ее установить.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = Новая версия уже скачана: { $version }. Ее нельзя установить, пока какое-либо приложение использует камеру.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Установка: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Не удалось установить: { $version }. Когда Garim будет перезапущен, он попробует снова.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Не удалось установить: { $version }. После перезапуска Garim ее можно будет установить снова.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Не удалось установить: { $version }. Пожалуйста, скачайте ее со страницы выпусков.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Не удалось скачать новую версию: { $version }. Garim попробует позже.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Не удалось скачать новую версию: { $version }. Нажмите «Установить сейчас», чтобы попробовать снова.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Не удалось скачать новую версию: { $version }. Пожалуйста, скачайте ее со страницы выпусков.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Если уйти с этого экрана, установка остановится.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim запускает программу установки. Windows запросит ваше разрешение.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Приложение использует Garim Camera, поэтому Garim остается открытым, а программа установки завершится, ничего не установив.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Приложение использует Garim Camera. Закройте его, а затем установите обновление.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Не удалось установить обновление. Завершите Garim и запустите программу установки со страницы выпусков; если какое-либо приложение использует Garim Camera, сначала закройте его.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = Обновление не установлено.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim обновлен до версии { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Не удалось установить обновление, потому что какое-то приложение использовало Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = Обновление не завершилось. Запустите программу установки со страницы выпусков.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = Обновление не завершилось.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = Скоро установка версии { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Пропустить
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Пожалуйста, установите Garim заново
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Не удалось завершить обновление. Пожалуйста, скачайте Garim со страницы выпусков и установите его заново. Когда это окно будет закрыто, Garim завершит работу.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = Обновление прервано
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Неизвестно, остался ли Garim на месте. Если Garim не запускается, пожалуйста, скачайте его со страницы выпусков и установите заново. Когда это окно будет закрыто, Garim завершит работу.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Лицензии открытого ПО
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim распространяется на условиях GNU General Public License версии 3 или более поздней и предоставляется без каких-либо гарантий. Входящие в него компоненты распространяются под собственными лицензиями.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim — свободное программное обеспечение: вы можете распространять и изменять его на условиях GNU General Public License версии 3 или любой более поздней версии. Гарантии не предоставляются.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Перечисленные ниже компоненты распространяются под собственными лицензиями. Текст лицензии Garim поставляется вместе с Garim; GNU General Public License также можно прочитать по адресу { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Прочитать полный текст GPL
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Что входит в Garim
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
licences-onnx-runtime-licence = MIT, с уведомлениями входящих в него компонентов
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT для значков из Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 или MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Фоновые изображения по умолчанию
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Созданы с помощью генерации изображений OpenAI; GPL-3.0-or-later в той мере, в какой на них распространяется авторское право
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Общественное достояние
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Библиотеки Rust, с которыми собран Garim
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Собственные лицензии

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License

### Machine-made translation, not read by a native speaker. Corrections are welcome.

# Help (docs/ui-spec.md section 2, item 5): one page of question rows,
# each a title that opens to its paragraphs. One message per identifier in
# `window::help_view::HELP_IDS`. English is the source and the fallback
# language. Quoted Settings labels must stay equal to their Settings
# strings.

# draft (help): not yet confirmed by the maintainer
help-title = Довідка
# draft (help): not yet confirmed by the maintainer
help-choose-title = Як вибрати Garim Camera
# draft (help): not yet confirmed by the maintainer
help-choose-1 = Виберіть Garim Camera в параметрах камери програми для відеоконференцій.
# draft (help): not yet confirmed by the maintainer
help-choose-2 = Якщо зустріч проходить у браузері, виберіть Garim Camera, коли сайт або браузер запитає, яку камеру використовувати.
# draft (help): not yet confirmed by the maintainer
help-missing-title = Garim Camera немає в списку
# draft (help): not yet confirmed by the maintainer
help-missing-1 = Повністю завершіть програму для відеоконференцій і відкрийте її знову.
# The next two are shown on macOS only.
# draft (help): not yet confirmed by the maintainer
help-missing-2 = Якщо Garim Camera досі немає, завершіть Garim і відкрийте його знову. У macOS 15 і новіших спершу вимкніть і знову ввімкніть Garim Camera в Системних параметрах. Поки вона вимкнена, жодна програма не може використовувати Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-missing-3 = Якщо це не допомогло, перезапустіть Mac. Якщо проблема не зникла, видаліть Garim Camera в Системних параметрах, перезапустіть Mac, а потім відкрийте Garim, щоб знову встановити Garim Camera.
# draft (help): not yet confirmed by the maintainer
help-grey-title = Інші бачать лише сіре зображення
# draft (help): not yet confirmed by the maintainer
help-grey-1 = Коли Garim не має зображення, яке можна надіслати, Garim Camera надсилає сіре.
# draft (help): not yet confirmed by the maintainer
help-grey-2 = Перевірте, чи працює Garim, потім відкрийте його вікно й подивіться, який стан там показано.
# draft (help): not yet confirmed by the maintainer
help-blurred-title = Усе зображення розмите
# draft (help): not yet confirmed by the maintainer
help-blurred-1 = Якщо все зображення розмите, Garim не знайшов вашого обличчя. Поверніться обличчям до екрана й освітіть обличчя.
# draft (help): not yet confirmed by the maintainer
help-blurred-2 = Що показувати, коли обличчя не знайдено, можна змінити в параметрах, у розділі «Коли обличчя не знайдено».
# draft (help): not yet confirmed by the maintainer
help-mask-blur-title = Обличчя розмите чи показане без маски, або зображення на мить зупиняється
# draft (help): not yet confirmed by the maintainer
help-mask-blur-1 = З ефектом «Маска» після запуску камери Garim розмиває обличчя, доки не зможе домалювати першу маску. Після цього він більше не розмиває жодного обличчя: обличчя, якому не вдається домалювати маску (людина, яка щойно зʼявилася в кадрі, третя людина, надто відвернуте обличчя), видно без неї. Якщо маска стає ненадійною, Garim може спершу кілька секунд надсилати попереднє зображення.
# draft (help): not yet confirmed by the maintainer
help-mask-blur-2 = Якщо маски не можна використовувати взагалі, обличчя залишаються розмитими. Виберіть інший ефект, а потім знову «Маска», і Garim спробує ще раз. Поки вікно Garim закрите, ніщо на екрані не повідомляє вам про це.
# draft (help): not yet confirmed by the maintainer
help-bare-title = Моє обличчя видно як є
# draft (help): not yet confirmed by the maintainer
help-bare-1 = Можливо, програма для відеоконференцій використовує не Garim Camera, а іншу камеру. Перевірте параметри камери в цій програмі.
# draft (help): not yet confirmed by the maintainer
help-bare-2 = Якщо в параметрах вибрано «Показувати як є», поки обличчя не знайдено, зображення надсилається нічим не прикритим.
# draft (help): not yet confirmed by the maintainer
help-bare-off = Якщо в розділі «Ефект для обличчя» вибрано «Вимкнено», зображення надсилається, і жодне обличчя на ньому не прикрите.
# draft (help): not yet confirmed by the maintainer
help-bare-windows = Поки вікно Garim згорнуте, закрите (Garim і далі працює в системному треї) або показує параметри, довідку чи екран, відкритий із параметрів, «Показувати як є» і «Вимкнено» не діють. Незабаром замість «Вимкнено» обличчя прикриваються, а замість «Показувати як є» діє «Розмити все зображення».
# draft (help): not yet confirmed by the maintainer
help-bare-later = Коли одне обличчя вже прикрите, нове обличчя (людина, яка заходить у кадр, або ваше власне після швидкого руху) може на мить залишитися не прикритим, доки Garim не почне стабільно його знаходити. Обличчя, яке Garim знаходить лише час від часу, може залишатися не прикритим. Тим часом Garim і далі показує, що обличчя прикриті.
# draft (help): not yet confirmed by the maintainer
help-show-title = Як навмисно показати обличчя
# draft (help): not yet confirmed by the maintainer
help-show-1 = Виберіть у програмі для відеоконференцій свою звичайну камеру.
# draft (help): not yet confirmed by the maintainer
help-show-off = Або виберіть «Вимкнено» в розділі «Ефект для обличчя»: обличчя не прикриватимуться, доки ви знову не виберете ефект або не перезапустите Garim.
# draft (help): not yet confirmed by the maintainer
help-stop-title = Як вимкнути відео
# draft (help): not yet confirmed by the maintainer
help-stop-1 = Скористайтеся кнопкою вимкнення відео в самій програмі для відеоконференцій.
# draft (help): not yet confirmed by the maintainer
help-exam-title = Програми для іспитів і прокторингу
# draft (help): not yet confirmed by the maintainer
help-exam-1 = Програми для іспитів і прокторингу можуть не приймати віртуальних камер і вважати їх використання порушенням правил. Garim не гарантує роботи з такими програмами.

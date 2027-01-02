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
installer-no-close-applications = Програма встановлення Garim не закриває інших програм. Запустіть її ще раз без параметра (/CLOSEAPPLICATIONS) або файлу параметрів, у якому задано їх закривати.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim відкритий. Завершіть його через піктограму в системному треї й спробуйте ще раз.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Програми, що використовують Garim Camera: { $names }. Закрийте всі вікна кожної з них і спробуйте ще раз. Якщо це повідомлення зʼявиться знову, зачекайте хвилину й спробуйте ще раз.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Програми, що використовують Garim Camera: { $names } та інші. Закрийте всі вікна кожної з них і спробуйте ще раз. Якщо це повідомлення зʼявиться знову, зачекайте хвилину й спробуйте ще раз.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Garim Camera використовує програма в іншому обліковому записі. Вийдіть із того облікового запису або закрийте в ньому браузер і програми для відеоконференцій, а потім спробуйте ще раз.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim або програма, яка використовувала якусь камеру відтоді, як цю програму відкрили (браузер чи програма для відеоконференцій), досі відкриті. Закрийте всі їхні вікна й спробуйте ще раз. Якщо це повідомлення зʼявиться знову, зачекайте хвилину й спробуйте ще раз. Можливо, Garim також працює в іншому обліковому записі.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Новішу версію Garim уже встановлено. Щоб встановити цю версію, спершу видаліть ту.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim встановлюється лише у власну папку в Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Папка Garim має незвичайні дозволи. Видаліть цю папку й запустіть програму встановлення ще раз.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Програмі встановлення Garim потрібна 64-розрядна Windows 10 версії 21H2 або новішої на процесорі Intel чи AMD (x64). Цей компʼютер не відповідає цій вимозі.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Програмі встановлення Garim для Arm потрібна Windows 11 на процесорі Arm (ARM64). Цей компʼютер не відповідає цій вимозі.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Якщо ця версія Garim не підписана, див. README.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Ваші параметри залишилися без змін.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Відкрийте Garim з меню Пуск.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Для роботи Garim потрібне середовище виконання Microsoft Visual C++ — безкоштовний компонент від Microsoft, якого на цьому компʼютері ще немає або є лише старіша версія. Його встановлюють один раз на компʼютер. Завантажте його за адресою нижче й встановіть, а потім знову запустіть програму встановлення Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Завантажити й встановити
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Середовище виконання Microsoft Visual C++ буде завантажено з Microsoft за адресою вище й встановлено. Це програмне забезпечення Microsoft, на яке поширюються умови Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Завантаження з Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Працює програма встановлення Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Середовище виконання встановлено. Натисніть «Встановити», щоб продовжити.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Середовище виконання встановлено. Натисніть «Встановити», щоб продовжити, і перезапустіть Windows, перш ніж відкривати Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Виконувалося інше встановлення, або програму встановлення Microsoft було закрито. Зачекайте трохи й натисніть кнопку ще раз.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Не вдалося завантажити або встановити середовище виконання. Встановіть його самостійно за адресою вище, а потім натисніть «Встановити».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Середовище виконання ще не встановлено. Скористайтеся кнопкою вище або встановіть його самостійно за адресою вище, а потім натисніть «Встановити».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Середовище виконання ще не встановлено. Встановіть його самостійно за адресою вище, а потім натисніть «Встановити».
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Для роботи Garim потрібне середовище виконання Microsoft Visual C++ — безкоштовний компонент від Microsoft, якого на цьому компʼютері ще немає або є лише старіша версія. Його встановлюють один раз на компʼютер.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Що робить програма встановлення
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Прочитайте це, перш ніж щось буде встановлено.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = Програма встановлення встановлює Garim у його власну папку в Program Files і додає його до меню Пуск для всіх користувачів цього компʼютера.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Вона реєструє камеру з назвою Garim Camera для всіх користувачів цього компʼютера. Програми, що показують список камер, зможуть її показати.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Щоб усе це прибрати, видаліть Garim зі списку інстальованих програм Windows у розділі Настройки > Програми. Папка з вашими параметрами Garim залишиться.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Коли автоматичні оновлення ввімкнено (а спочатку вони ввімкнені), Garim запитує GitHub, чи є новіша версія, незабаром після запуску й приблизно раз на день під час роботи. Новішу версію він завантажує сам і, повідомивши про це у своєму вікні, запускає програму встановлення цієї версії. Потім Windows попросить вас це дозволити.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Ці запити не містять нічого про вас або цей компʼютер понад те, що містить будь-який запит: GitHub бачить вашу мережеву адресу, а завантаження показує, що ця копія не найновіша. Щоб усе це вимкнути, відкрийте параметри в Garim і вимкніть автоматичні оновлення. Заява про конфіденційність:

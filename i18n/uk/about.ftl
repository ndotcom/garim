### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Нещодавно я сходив на побачення наосліп з особливою людиною — і дуже сподіваюся, що в нас усе складеться. Не так давно вона розповіла, що від маски, яку доводиться носити щодня сім годин поспіль на відеозаняттях, у неї дуже страждає шкіра.
about-readme-2 = Я весь час думав, чим можу допомогти. Писати код — це, мабуть, єдине, що я вмію добре, тож я вирішив зробити все сам. Мені здавалося, що стане трохи легше, якщо на екрані можна буде виглядати в масці, насправді її не вдягаючи.
about-readme-3 = Мабуть, з тією самою проблемою стикаються й інші, тож я вирішив зробити програму безкоштовною для всіх. Замість плати, якщо ця програма хоч трохи вам допоможе, будь ласка, побажайте нам удачі. Приємного користування!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Автор
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Імʼя
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Нікнейм
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Я створюю вебсайти й програми та консультую. Завжди радий запитам щодо розробки.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Вебсайт
# draft (A4-6): not yet confirmed by the maintainer
about-email = Електронна пошта
# draft (A4-6): not yet confirmed by the maintainer
about-version = Версія

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Перевірити зараз
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Якщо натиснути цю кнопку, Garim один раз запитає GitHub, чи є новіша версія. GitHub і центри сертифікації, що засвідчують сертифікат GitHub, можуть бачити IP-адресу цього компʼютера, а DNS-сервер мережі — до якого сайту йде запит.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim приблизно раз на день запитує GitHub, чи є новіша версія. GitHub і центри сертифікації, що засвідчують сертифікат GitHub, можуть бачити IP-адресу цього компʼютера, а DNS-сервер мережі — до якого сайту йде запит. Це можна вимкнути в параметрах.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Ця копія Garim не перевіряє оновлення сама.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Ця копія Garim не може оновитися сама. Завершіть Garim, відкрийте завантажений образ диска Garim, перетягніть із нього Garim у папку Програми (замінивши той, що там є), а потім відкрийте його звідти.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Перевірка наявності оновлень…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = У вас найновіша версія
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Доступна нова версія: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Не вдалося перевірити
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Ця версія Garim надто стара, щоб прочитати відомості про оновлення. Перегляньте сторінку випусків.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Випуски
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim записує в журнал, що він робив, із зазначенням часу й без жодних зображень. Якщо ви повідомляєте про проблему, файли з цієї папки стануть у пригоді.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Відкрити папку журналів

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Встановити зараз
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Доступна нова версія: { $version }. Garim не може встановити її на цьому Mac.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Доступна нова версія: { $version }. Її можна буде встановити, коли Garim Camera буде ввімкнена.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Доступна нова версія: { $version }. Garim не можна змінити там, де він розташований.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Доступна нова версія: { $version }. Ця копія Garim не може встановлювати нові версії.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Доступна нова версія: { $version }. Натисніть «Встановити зараз», щоб завантажити й встановити її.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Завантаження нової версії: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = Нову версію завантажено: { $version }. Коли вікно Garim буде закрите й жодна програма не використовуватиме камеру, Garim спробує її встановити.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = Нову версію завантажено: { $version }. Натисніть «Встановити зараз», щоб її встановити.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = Нову версію завантажено: { $version }. Натисніть «Встановити зараз», щоб її встановити. Інакше, коли вікно Garim відкриють наступного разу й жодна програма не використовуватиме Garim Camera, Garim повідомить про це, а потім спробує її встановити.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = Нову версію завантажено: { $version }. Її не можна встановити, поки камеру використовує якась програма.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Встановлення: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Не вдалося встановити: { $version }. Коли Garim буде перезапущено, він спробує ще раз.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Не вдалося встановити: { $version }. Коли Garim буде перезапущено, її можна буде встановити знову.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Не вдалося встановити: { $version }. Завантажте її зі сторінки випусків.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Не вдалося завантажити нову версію: { $version }. Garim спробує ще раз пізніше.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Не вдалося завантажити нову версію: { $version }. Натисніть «Встановити зараз», щоб спробувати ще раз.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Не вдалося завантажити нову версію: { $version }. Завантажте її зі сторінки випусків.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Якщо вийти з цього екрана, встановлення буде зупинено.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim запускає програму встановлення. Windows попросить вашого дозволу.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Garim Camera використовує одна з програм, тому Garim залишиться відкритим, а програма встановлення завершиться, нічого не встановивши.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Garim Camera використовує одна з програм. Закрийте її, а потім встановіть оновлення.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Не вдалося встановити оновлення. Завершіть Garim і запустіть програму встановлення зі сторінки випусків; якщо Garim Camera використовує якась програма, спершу закрийте її.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = Оновлення не встановлено.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim оновлено до версії { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Не вдалося встановити оновлення, бо Garim Camera використовувала якась програма.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = Оновлення не завершилося. Запустіть програму встановлення зі сторінки випусків.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = Оновлення не завершилося.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = Скоро буде встановлено { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Пропустити
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Встановіть Garim ще раз
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Не вдалося завершити оновлення. Завантажте Garim зі сторінки випусків і встановіть його ще раз. Garim завершить роботу, коли це вікно буде закрито.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = Оновлення перервано
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garim може бути на місці, а може й ні. Якщо Garim не запускається, завантажте його зі сторінки випусків і встановіть ще раз. Garim завершить роботу, коли це вікно буде закрито.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Ліцензії відкритого коду
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim поширюється за ліцензією GNU General Public License версії 3 або новішої й надається без жодних гарантій. Складники, які він містить, зберігають власні ліцензії.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim — вільне програмне забезпечення: ви можете поширювати та змінювати його за умовами GNU General Public License версії 3 або будь-якої новішої версії. Воно надається без жодних гарантій.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Наведені нижче складники зберігають власні ліцензії. Текст ліцензії Garim постачається разом із Garim; GNU General Public License також можна прочитати за адресою { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Прочитати повний текст GPL
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Що входить до Garim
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
licences-onnx-runtime-licence = MIT, разом із повідомленнями складників, які вона містить
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT для піктограм із Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 або MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Стандартні фонові зображення
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Створено за допомогою генерації зображень OpenAI; GPL-3.0-or-later тією мірою, якою на них поширюється авторське право
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Суспільне надбання
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Бібліотеки Rust, з якими зібрано Garim
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Власні ліцензії

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License

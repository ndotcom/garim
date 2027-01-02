### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Обличчя прикрито
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Обличчя прикрито · { $app }
state-badge-resting = Очікування
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Триває попередній перегляд
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Закриття камери
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Камеру не звільнено
state-badge-setup-needed = Потрібне налаштування
state-badge-normal-camera = Використовується звичайна камера
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Використовується звичайна камера · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Пошук обличчя
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Пошук обличчя · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Зупинено
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Підготовка
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Підготовка · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = У кадрі нікого
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = У кадрі нікого · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Не вдається прикрити
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Зображення іншої програми
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Немає зʼєднання
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Перевірте камеру
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Немає камери
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Перевірте камеру
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Обличчя не прикриваються
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Обличчя не прикриваються · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = У { $app } ваше обличчя нічим не прикрите
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Обличчя не знайдено, тому зображення розмите
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Обличчя не знайдено. Зображення залишається розмитим, поки Garim не може переконатися, що його піктограма є в системному треї
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Обличчя не знайдено, тому надсилається чорне зображення
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Обличчя не знайдено, тому надсилається застиглий останній кадр
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Обличчя не знайдено, тому зображення надсилається як є
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Зараз маску не вдається домалювати, тому надсилається застиглий останній кадр
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = Обличчю ще не домальовано маску, тому воно розмите
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = Ефект «Маска» не можна використати, тому обличчя розмиті
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Одному з облич зараз не домальовано маску, тому його видно
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Ефект для обличчя — «Вимкнено», але це не діє, поки Garim не може переконатися, що його піктограма є в системному треї
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = Фон готується, тому все зображення розмите
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = Фон готується, тому надсилається лише фонове зображення
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = Фон готується, тому надсилається лише однотонне зображення
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = Ефект фону не може працювати, тому все зображення розмите
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = Ефект фону не може працювати, тому надсилається лише фонове зображення
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = Ефект фону не може працювати, тому надсилається лише однотонне зображення
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Не можна використати картинки, більші за 15 МБ
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Не можна використати картинки, у яких сторона довша за 4096 пікселів
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Цей файл не вдається прочитати як картинку PNG або JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = На цій картинці немає нічого, що Garim міг би намалювати
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Не вдалося зберегти вашу картинку, тому вона не використовується
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Не вдалося видалити копію вашої картинки
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Вашу картинку не знайдено. Виберіть її ще раз
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Ваша картинка прикриває обличчя не повністю
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Обличчя не знайдено. Якби якась програма використовувала Garim Camera, за поточного параметра зображення надсилалося б як є
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim зупинився. Програма для відеоконференцій може ще показувати останнє зображення, де обличчя не прикрите
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Ефект для обличчя — «Вимкнено», тому обличчя надсилаються нічим не прикритими
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Ефект для обличчя — «Вимкнено». Обличчя не прикриваються
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim не надсилає відео
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Не вдалося прикрити обличчя, тому Garim вимкнув камеру
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim не зміг підготуватися до відкриття камери. Спробуйте ще раз або завершіть Garim і відкрийте його знову
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Не вдалося почати прикривати обличчя, тому надсилається порожнє зображення
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Інша програма надсилає зображення в Garim Camera. Це не зображення від Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim не може надсилати зображення в Garim Camera. У програми для відеоконференцій нічого не надходить
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Не вдається відкрити камеру. Можливо, її використовує інша програма або її відʼєднано
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = Камера не дає зображення, яке Garim може використати
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Жодної камери не підʼєднано. Підʼєднайте камеру й натисніть «Повторити»
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim не може використати формат зображення цієї камери
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Не вдалося почати прикривати обличчя. Garim не вмикав камеру
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim запуститься, щойно ви дозволите доступ до камери
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = Вибрану камеру не знайдено. Підʼєднайте її або виберіть іншу
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim не зміг звільнити камеру. Якщо ви завершите Garim, камеру буде звільнено
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Виберіть Garim Camera в параметрах камери програми для відеоконференцій
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Ця копія Garim не може оновитися сама. Що робити, сказано в розділі «Параметри» > «Версія»
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = Оновлення не встановлено. Що робити, сказано в розділі «Параметри» > «Версія»
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Закрити повідомлення

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Доступ до камери вимкнено
        [windows] Доступ до камери вимкнено
       *[linux] Немає дозволу відкривати камеру
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Увімкніть доступ до камери для Garim у Системних параметрах. Потім завершіть Garim і відкрийте його знову
        [windows] Увімкніть у Настройках Windows доступ до камери для класичних програм
       *[linux] Перевірте, чи може ваш обліковий запис користуватися камерою
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Відкрити параметри камери
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Як перемкнутися
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Повторити
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Вибрати камеру

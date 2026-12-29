### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Параметри
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Камера
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Типова камера
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Типова камера ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · не підʼєднано
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Камера без назви
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = Камера, яка використовується, зміниться, коли відеопрограма відʼєднається.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Коли обличчя не знайдено
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Розмити все зображення
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Вимкнути відео
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Зупинити на останньому кадрі
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Показувати як є
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Не діє, поки ефект для обличчя — «Вимкнено»
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Коли обличчя не знайдено, усе зображення сильно розмивається.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Коли обличчя не знайдено, усе зображення стає чорним.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Якщо обличчя не вдається прикрити, як-от коли ви сильно відвернулися, застигає останній прикритий кадр.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Навіть коли обличчя не знайдено, зображення надсилається як є, нічим не прикрите.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Показувати зображення як є, коли обличчя не знайдено?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Поки обличчя не знайдено, зображення, нічим не прикрите, надходить у програму для відеоконференцій як є.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Поки вікно Garim згорнуте, закрите (Garim і далі працює в системному треї) або показує параметри, довідку чи екран, відкритий із параметрів, цей параметр не діє: незабаром замість нього діє «Розмити все зображення».
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Прикривати й далі
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Показувати як є
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Наскільки прикривати
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Із запасом
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Щільно
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = З великим запасом
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Мова системи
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
settings-language-note = Зміниться під час наступного відкриття Garim.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Автоматичні оновлення
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Увімкнено
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Вимкнено
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim сам завантажує нові версії. Коли ви відкриєте його вікно, він повідомить про це, а потім попросить Windows їх встановити.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = Як зʼявився Garim

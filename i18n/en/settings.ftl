# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Settings
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Camera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Default camera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Default camera ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · not connected
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Unnamed camera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = The camera in use changes after the video app disconnects.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = When no face is found
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Blur the whole picture
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Turn the video off
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Freeze on the last scene
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Show as is
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Not used while Cover style is Off
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = When no face is found, the whole picture is blurred strongly.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = When no face is found, the whole picture turns black.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = When the face cannot be covered, such as when you turn far aside, the picture pauses on the last covered scene.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Even when no face is found, the picture goes out as it is, uncovered.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Show the picture as is when no face is found?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = While no face is found, the uncovered picture goes to the meeting app as it is.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } While Garim's window is minimised, is closed to the tray, or shows Settings, Help or a screen opened from Settings, this setting is not used: soon "Blur the whole picture" is used in its place.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Keep it covered
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Show as is
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Cover size
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Roomy
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Snug
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Very roomy
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Follow the system language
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
settings-language-note = Changes the next time Garim opens.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Automatic updates
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = On
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Off
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim downloads new versions by itself. When you open its window it says so, then asks Windows to install.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = The story behind Garim

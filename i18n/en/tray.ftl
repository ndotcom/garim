# The tray menu's own items (docs/ui-spec.md section 5) and the question
# shown when a quit would cut an app's video. The menu's first line, the
# state sentence, comes from state.ftl. One message per identifier in
# `i18n::TRAY_IDS`. `$app` is an application's name as the system reports
# it; it is never translated. English is the source and the fallback
# language.

# draft (M6): not yet confirmed by the maintainer
tray-open = Open Garim
# draft (A4-6): not yet confirmed by the maintainer
tray-settings = Settings
# draft (help): not yet confirmed by the maintainer
tray-help = Help
# draft (M6): not yet confirmed by the maintainer
tray-quit = Quit Garim
# draft (quit question): not yet confirmed by the maintainer
tray-quit-ask-title = Quit Garim?
# draft (quit question): not yet confirmed by the maintainer
tray-quit-ask = { $app } is using Garim Camera. If you quit Garim, that app no longer gets your video.
# draft (quit question): not yet confirmed by the maintainer
tray-quit-ask-no-app = An app is using Garim Camera. If you quit Garim, that app no longer gets your video.
# draft (quit question): not yet confirmed by the maintainer
tray-quit-ask-keep = Keep using Garim
# draft (quit question): not yet confirmed by the maintainer
tray-quit-ask-quit = Quit anyway

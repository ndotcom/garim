# The tray menu's own items (docs/ui-spec.md section 5) and the sentence
# shown when its Quit is refused. The menu's first line, the state
# sentence, comes from state.ftl. One message per identifier in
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
# draft (M6): not yet confirmed by the maintainer
tray-quit-refused = { $app } is using Garim Camera. Stop the video there first, then quit Garim.
# draft (M6): not yet confirmed by the maintainer
tray-quit-refused-no-app = An app is using Garim Camera. Stop the video there first, then quit Garim.
# draft (M6): not yet confirmed by the maintainer
tray-quit-refused-ok = OK
# The refusal dialog's name for a screen reader; not shown on screen.
# draft (a11y): not yet confirmed by the maintainer
tray-quit-refused-name = Can't quit Garim yet

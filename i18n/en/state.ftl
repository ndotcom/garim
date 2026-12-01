# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Face covered
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Face covered · { $app }
state-badge-resting = Resting
state-badge-setup-needed = Setup needed
state-badge-normal-camera = Normal camera in use
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Normal camera in use · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Looking for a face
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Looking for a face · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Your face shows uncovered in { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = No face found, so the picture is blurred
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = No face found, so a solid frame is being sent
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-image = No face found, so the background image is being sent
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = No face found, so the picture is going out as it is

## Camera permission panel

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title = Camera access is off
# macOS wording; per-system text is decided with the window task (Firefox selects with PLATFORM(), Chromium keeps per-system strings)
# draft (M6): not yet confirmed by the maintainer
state-panel-permission-body = Turn on camera access for Garim in System Settings

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Open camera settings
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = How to switch

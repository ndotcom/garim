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
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Previewing
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Closing the camera
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Camera not released
state-badge-setup-needed = Setup needed
state-badge-normal-camera = Normal camera in use
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Normal camera in use · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Looking for a face
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Looking for a face · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Stopped
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Getting ready
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Getting ready · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = No one in view
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = No one in view · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Can't cover
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Another program's picture
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Not connected
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Check camera
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = No camera
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Check camera
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Not covering
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Not covering · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Your face shows uncovered in { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = No face found, so the picture is blurred
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = No face found. The picture stays blurred while Garim can't confirm its icon is in the system tray
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = No face found, so a black frame is being sent
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Can't find a face, so the last picture is being sent as a still
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = No face found, so the picture is going out as it is
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = The mask can't be placed right now, so the last picture is being sent as a still
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = The face isn't masked yet, so it is blurred
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = The Mask style can't be used, so faces are blurred
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = A face isn't masked right now, so it is showing
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Cover style is Off, but that isn't in effect while Garim can't confirm its icon is in the system tray
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = The background is getting ready, so the whole picture is blurred
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = The background is getting ready, so only the background image is being sent
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = The background is getting ready, so only a solid frame is being sent
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = The background effect can't run, so the whole picture is blurred
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = The background effect can't run, so only the background image is being sent
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = The background effect can't run, so only a solid frame is being sent
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Pictures larger than 15MB can't be used
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Pictures longer than 4096 pixels on a side can't be used
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = This file can't be read as a PNG or JPEG picture
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = There is nothing in this picture to draw
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Your picture couldn't be kept, so it isn't used
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = The picture's copy could not be removed
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Your picture can't be found. Choose it again
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Your picture doesn't cover the whole face
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = No face found. With the current setting the picture goes out as it is
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim stopped. The meeting app may still show your last picture, with your face uncovered
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Cover style is Off, so faces are sent uncovered
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Cover style is Off. Faces are not covered
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim isn't sending video
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Couldn't cover faces, so the camera was turned off
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim couldn't get ready to open the camera. Try again, or quit Garim and open it again
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Couldn't start face covering, so a blank frame is being sent
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Another program is feeding Garim Camera. This is not Garim's picture
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim can't send the picture to Garim Camera. Nothing is going out to meeting apps
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Can't open the camera. Another app may be using it, or it was disconnected
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = The camera isn't giving a picture Garim can use
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = No camera is connected. Connect one, then press Try again
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim can't use this camera's picture format
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Couldn't start covering faces. The camera was not turned on
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim starts as soon as you allow camera access
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = The camera you chose can't be found. Connect it or choose another
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim couldn't release the camera. Quitting Garim releases it
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Choose Garim Camera in your meeting app's camera settings
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = This copy of Garim can't update itself. Settings, then Version, says what to do
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = The update was not installed. Settings, then Version, says what to do
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Close message

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Camera access is off
        [windows] Camera access is off
       *[linux] No permission to open the camera
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Turn on camera access for Garim in System Settings. Then quit Garim and open it again
        [windows] Turn on camera access for desktop apps in Settings
       *[linux] Check that your account may use the camera
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Open camera settings
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = How to switch
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Try again
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Choose camera

# How covering works

What Garim covers, how, and what it sends when it cannot. Back to the
[README](../README.md).

## Cover styles

- **Mask**: a 3D mask drawn over the lower half of your face, in one of two
  shapes (**First**, **Second**) and six colours. The eyes stay visible by
  design.
- **Mosaic**: the face pixelated; fine, medium or coarse.
- **Emoji**: the face covered by one of six emoji, or by **My picture**, a
  PNG or JPEG you choose. What the emoji or picture does not reach, lags
  behind or leaves transparent stays visible.
- **Off**: faces are not covered. Garim does not ask before this choice
  and does not keep it: it ends when you choose another style or start
  Garim again.

**Background**: as is, blurred, or replaced by a picture (24 come with
Garim). The person's outline is drawn a little inside the person, so that
no band of the room shows round it: thin things at the outline (a
headset's microphone boom, a strand of hair, a finger held apart) may not
be drawn, and a narrow gap (between an arm and the body, between fingers)
may show the room. With the blurred background a soft glow of the person's
own colours stays round the outline.

Settings has what happens when no face is found, the cover size (roomy,
snug, very roomy), the camera, the language and automatic updates.

## Which faces are covered

Garim treats something as a face only once
its detector is fairly sure of it (a score of 0.45). Faces already in the
picture when the camera starts are covered as soon as they are detected so
(under Mask, blurred until the first mask). After that Garim covers a face
once it has found it steadily (about a third of a second). So a face that
appears later (someone who comes into the picture, or your own face after
a quick move) may not be covered for a moment, and a face Garim finds only
now and then may stay uncovered. A face whose detections all score lower
(seen in hard cases: a far face partly hidden, a face lying sideways, a
small face at the picture's edge) is not covered until one reaches that
score, also at the start: alone in the
picture, it gets the "When no face is found" picture; beside a covered
face, it is sent uncovered. Meanwhile Garim goes on saying that faces are
covered. This holds under every cover style. The other way round, an
object the detector takes for a face (seen: hands) is covered.

## When no face is found

The output follows the setting of that name:

- **Blur the whole picture** (the default).
- **Turn the video off**: a black picture.
- **Freeze on the last scene** in which faces were covered, for at most a
  minute; then the video is off.
- **Show as is**. Apart from **Off**, this is the only setting whose
  purpose is to send a bare face. Garim asks before switching to it, and its
  window says so while it happens.

0.1.0 has no person detector, so an empty room is not passed through: it
gets the "When no face is found" picture (by default, the whole picture
blurred).

Start-up, a camera change and any error send a plain grey picture, never the
raw camera picture. While Garim is not running, an app reading Garim
Camera sees a plain grey picture for up to ten seconds and then a picture
without words: Garim's icon and a crossed-out camera.

## The Mask style

**The Mask style** works differently from the others, on purpose. When the
camera starts, a face is blurred until its first mask is drawn. From then
on Garim draws no blur box: a face that has no mask at that moment is sent
as the camera sees it. That is a third person (Garim masks at most two
faces), a face turned too far, a face that has just appeared, or a face
that comes back after being out of sight. When a face's mask can no longer
be trusted, the picture may first stand still on an earlier frame for up to 11 seconds (1
second when another face is masked); after that the face shows without its
mask until Garim can place it again. Once such a face has shown for about a
second in all, Garim's
window says "A face isn't masked right now, so it is showing", and only
while the window shows the picture; nothing says it while the window is
closed, and the rest of the window and the tray go on saying faces are
covered. With Mosaic or Emoji, a third face and a face turned far aside
are covered too; a face that has just appeared can still show for
a moment under every style.

The mask's own limits are in [Known limits](known-limits.md#the-mask).

## Menu bar and tray

Garim's icon shows its state. Its menu opens the
window, Settings and Help, and quits Garim. While an app is known to be
using Garim Camera, Quit asks first: **Keep using Garim** or **Quit
anyway**; after a quit that app no longer gets your video. On
macOS a click on the icon opens the menu, and Garim opens your camera only
while an app is reading Garim Camera or Garim's window shows its main
screen.

**On macOS an app can start Garim.** Once you have opened Garim's window
yourself with Garim Camera switched on, an app that opens Garim Camera
starts Garim when it is not running. That Garim has no window (its icon is
in the menu bar), sends its picture a few seconds later, and quits by
itself about 30 seconds after the last app stops reading; once you open
its window it stays. For this macOS keeps a background item for Garim and
shows its own notice about it once; you can switch it off under System
Settings > General > Login Items & Extensions. Without camera access
granted, such a start sends nothing and ends after 30 seconds.

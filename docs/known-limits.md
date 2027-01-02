# Known limits of 0.1.0

The limits of Garim 0.1.0 that are known. Back to the [README](../README.md).

## The mask

- The eyes are not covered. The mask's upper edge can cover the inner
  corners of the eyes (on up to about a fifth of masked frames in some
  recordings), more often with the chin raised, and the very tip of the
  chin can show. On a small face the lower lip's lower edge can show below
  the mask; with the head about 10 cm from the camera, a few pixels at the
  second shape's side edge can be bare.
- A mask kept on a face turned far aside can leave the nose uncovered. Such
  a frame can stand for up to 11 seconds (1 second beside other masked
  faces), or be the frame held by **Freeze on the last scene**.
- On a deeply bowed head the mask can sit off the face for a few frames.
- A face about 16 cm from the camera makes the picture stutter; so can two
  masked faces on a busy computer.
- With Mask, **Freeze on the last scene** can show the black picture instead
  of a frozen scene.
- If masks cannot be used at all, faces stay blurred and only Garim's window
  says why. Choosing another style and then Mask again makes Garim try again.

## The camera

- Garim opens your camera in a second process of its own, which it ends
  when nobody needs the picture: Activity Monitor or Task Manager shows two
  entries for Garim while the camera is on. After Garim's window is hidden
  and no app reads Garim Camera, the camera is released within a few
  seconds at most (about half a second in the project's own tests).
- If that second process stops answering, the other side sees Garim's grey
  picture, never your camera's, and after some seconds the window shows the
  camera row with **Try again**. Garim does not start it again by itself.
- macOS: while another app's window covers Garim's window completely, Garim
  treats its window as hidden: the camera stops unless an app is reading
  Garim Camera, and starts again when the window is uncovered. On Windows a
  covered window counts as shown.
- macOS: starting that second process uses a system function that Apple
  does not document. If a later macOS removes it, the camera will not start
  until Garim is updated; Garim itself still opens and can update. It was
  tried on macOS 26 only.
- Waking the computer from sleep with Garim running was not tried on a
  device by the project.

## Setup and use

- macOS: if you turn Garim Camera off and on in System Settings while Garim
  runs, or the setup guide cannot finish, quit Garim and open it again; the
  guide's last screen says what else to try.
  <!-- pending: restated from the set-up screens as released -->
- A camera that has not been used for a while may send nothing for a few
  seconds right after it starts. Garim shows its grey picture until frames
  come; after ten seconds with no picture the window shows the camera row
  with **Try again**.
- If the other side sees grey while Garim's window says the face is covered,
  quit Garim and open it again. Where Garim can see that Garim Camera is not
  taking its frames, the window says **Not connected**.
- macOS: to remove Garim, move it from Applications to the Trash; macOS then
  asks to remove Garim Camera too. Settings stay in
  `~/Library/Application Support/garim/`, and macOS keeps its record of
  Garim's background item.
  <!-- pending: verified on the published 0.1.0 -->
- Not in 0.1.0: Intel Macs, Windows on ARM64, Linux, person detection, a
  high-contrast theme, text that follows the display scaling.

Windows has its own list: [Garim on Windows](windows.md).

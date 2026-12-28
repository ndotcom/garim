# Pictures in the documents

The pictures in this directory are shown in the README and the documents.
They are never packaged with Garim, and they are **not under
GPL-3.0-or-later**: the pictures that show a person are made from a stock
photograph and carry its terms, below. The person shown is from that stock
photograph and is not a user of Garim. The original photograph is not in
this repository; only pictures of Garim's window made from it are. The
parts of a picture that come from Garim and its bundled assets keep their
own licences.

## The photograph

- Page: https://unsplash.com/photos/young-woman-talking-to-the-camera-in-a-colorful-room-cgwnTI9Hokw
  ("Young woman talking to the camera in a colorful room")
- Author, as the page names them: Vitaly Gariev (unsplash.com/@silverkblack)
- Licence: the Unsplash License, https://unsplash.com/license; the page says
  "Free to use under the Unsplash License" (not an Unsplash+ picture)
- Published (page): 2025-09-26. Fetched: 2026-12-28
- Original file: 3840 x 2160 pixels, 535,453 bytes, SHA-256
  `9ef6026759d81ac818abb42301239607155c19f5b2b00a710bf4bdc73ff70701`

The licence, as read at its source on 2026-12-28 (the pages show no date):

- https://unsplash.com/license grants an "irrevocable, nonexclusive,
  worldwide copyright license" to "download, copy, modify, distribute,
  perform, and use images from Unsplash for free", "including for
  commercial purposes, without permission from or attributing the
  photographer or Unsplash."
- Not permitted: "Images cannot be sold without significant modification."
  and "Compiling images from Unsplash to replicate a similar or competing
  service."
- https://unsplash.com/terms, section 5: "the Unsplash License does not
  include the right to use:" "Trademarks, logos, or brands that appear in
  Images"; "People's images if they are recognizable in the Images"; "Works
  of art or authorship that appear in Images". The page of the photograph
  states nothing about a model release. The licence covers the
  photographer's rights and not the rights of the person shown; the
  maintainer decided to use such a photograph knowing that (2026-12-28).

## How the pictures were made

The crop: none. The whole frame was scaled to 1280 x 720:

```sh
ffmpeg -loglevel error -y -i B1-unsplash-cgwnTI9Hokw-woman-talking-to-camera.jpg \
  -vf "crop=iw:ih,scale=1280:720:flags=lanczos" -frames:v 1 B1.png
```

Each picture is Garim's own window, saved by the development example
`fake_video` with `--shot` (a release build of Garim before 0.1.0: main at
6ebe3527, after 0.0.12, plus the example's own change that feeds a still,
commit aa869b97 on the branch `feat/example-picture-face`; no product file
differs from main). The still was fed to the real pipeline as a camera would be: the
bundled face detector, the landmark model, the covers and the background
model drew what the window shows. Each file is 840 x 1176 pixels. In every
picture the face is covered.

The background in `main-background-*.png` was separated by the landscape
segmentation model; an installed Garim on macOS uses the multiclass model
when it is present, so the outline on a Mac can differ from the picture.

`<B1>` stands for the scaled still, `<ort>` for the ONNX Runtime library;
every run had `ORT_DISABLE_TELEMETRY=1 ORT_RUNNING_UNIT_TESTS=1` set.

| File | Style | Command |
| --- | --- | --- |
| `main-mask-en.png`, `main-mask-ko.png` | Mask (first shape, white) | `fake_video mask --face picture <B1> --onnxruntime <ort> --language en\|ko --theme light --shot <file>` |
| `main-mosaic-en.png`, `main-mosaic-ko.png` | Mosaic | `fake_video mosaic --face picture <B1> --onnxruntime <ort> --language en\|ko --theme light --shot <file>` |
| `main-emoji-en.png`, `main-emoji-ko.png` | Emoji | `fake_video emoji --face picture <B1> --onnxruntime <ort> --language en\|ko --theme light --shot <file>` |
| `main-background-en.png`, `main-background-ko.png` | Mask, with the bundled background picture `assets/backgrounds/warm-living.jpg` (ADR-0031) | `fake_video mask --face picture <B1> --onnxruntime <ort> --background image --language en\|ko --theme light --shot <file>` |

The emoji in `main-emoji-*.png` is Noto Emoji's (Apache-2.0,
`assets/covers/`), and the window's typeface and icons are the bundled
ones (`THIRD_PARTY.md`).

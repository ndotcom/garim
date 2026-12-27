# Sources of the "Garim is not running" picture

`not-running.png` is the frame Garim Camera's drivers show while Garim
is not running (ADR-0012 rule 1). It has no words, by the maintainer's
choice of 2026-12-27, so one file serves every language. It is 1280 x
720 pixels, 8-bit RGBA, and every pixel is opaque. The app icon fills
the rectangle x 512, y 143, 256 x 256; the glyph is drawn in the
rectangle x 592, y 481, 96 x 96; outside these two rectangles every
pixel is exactly 0x80, 0x80, 0x80, 0xFF, the drivers' neutral grey. No
optimiser or other tool is run on `not-running.png`: one may rewrite its
colour type or bit depth, and the test pins the file as 8-bit RGBA with
every alpha 0xFF; the macOS camera extension is to accept only a
picture of 8 bits per channel, RGB or RGBA, in which every alpha is
0xFF.

## What it is made of

The icon in this picture is `assets/icon/garim-256.png`, a render of
the app icon; what follows is that icon's record, copied whole from
`assets/icon/SOURCES.md`; in it, 'this file' and 'the source' mean
`assets/icon/garim-source.webp`.

`garim-source.webp` is the app icon as the project's maintainer
contributed it on 2026-12-08 (1932 x 1932, RGBA WebP, SHA-256
2ea6987edcf3267fafdbbbf3cce70696b8af1d5e5e80f7ffc48cec0a3fd4ce6f).
The maintainer made it in November 2026 with OpenAI's image generation
in ChatGPT, on a personal ChatGPT Pro account. Its blemishes were then
removed with a saved assistant skill that no longer exists (which tool
or model it used is not recorded), and it was enlarged in Adobe
Photoshop (which function is not recorded). It is a generated image,
cleaned up and enlarged with software, not a hand-drawn one.

The maintainer contributes it to Garim under the project's licence,
GPL-3.0-or-later. OpenAI's Terms of Use (effective 2026-01-01) assign
to the user OpenAI's rights in the output "if any" and set no
condition on its use or redistribution. The generated part may not be
subject to copyright (U.S. Copyright Office, 88 Fed. Reg. 16190,
2023; other jurisdictions not examined); the licence applies to the
extent that the file is subject to copyright, and this file claims
none beyond that.

Provenance: the copy received carries no C2PA metadata (its WebP
chunks are VP8X, ICCP, ALPH and VP8); the files derived from it carry
none. OpenAI states that its images may also carry an invisible
SynthID watermark, which derived files may keep.

The sentence of the terms, in full: "We hereby assign to you all our
right, title, and interest, if any, in and to Output." (OpenAI, Terms
of Use, effective 2026-01-01, https://openai.com/policies/terms-of-use/)

The terms of the tool behind the blemish removal could not be read, as
it is not recorded; the maintainer chose to proceed without it
(2026-12-08). Adobe's terms on what Photoshop produces: "We do not claim
any ownership rights to your Content." (Adobe General Terms of Use,
section 4.2, effective 2025-10-03, https://www.adobe.com/legal/terms.html),
and for its generative features: "The Input and Output are your Content
(and are not Content Files or Sample Files) and all provisions governing
Content in the Terms apply to the Input and Output." (Adobe Generative AI
Product Specific Terms, section 1, effective 2026-04-23,
https://www.adobe.com/go/adobe-gen-ai-addl-terms). Nothing found in
these, or in Adobe's Software Product Specific Terms (2024-06-18), sets
a condition on distributing the output.

The glyph is Lucide's `video-off` icon at tag 1.91.0, `video-off.svg`
here, byte for byte as fetched from
https://raw.githubusercontent.com/lucide-icons/lucide/1.91.0/icons/video-off.svg.
Its licence is ISC; the notice is `assets/icons/LICENSE`, Lucide's own
licence file, which Garim ships already. It was rendered to
`video-off-96.png` with the command below. Only the render's alpha is
used: the picture's glyph is that alpha in the one colour #171717 over
the grey (contrast 4.54:1 on 0x80 grey; WCAG 2.1 success criterion
1.4.11 asks 3:1 for graphical objects).

The composition was made on 2026-12-28 by `compose.py`, a program of
Garim's, run by the project's coding assistant; no person changed a
pixel afterwards. The composition is under the project's licence,
GPL-3.0-or-later, to the extent that the file is subject to copyright.
The glyph in it remains Lucide's, under ISC (notice:
`assets/icons/LICENSE`); the icon in it is a render of the generated
image recorded above.

## How to make it again

From the repository root:

    rsvg-convert -w 96 -h 96 assets/not-running/video-off.svg -o assets/not-running/video-off-96.png
    python3 assets/not-running/compose.py assets/not-running/not-running.png

The first ran with `rsvg-convert version 2.63.2` (cairo 1.18.6); the
second with Python 3.15.0 (zlib 1.2.12); both on macOS 26.6.2 (build
25G83) on arm64. The script's doc comment has the arithmetic. Edit the
inputs or the script and run both commands again; do not edit a PNG by
hand.

The hashes prove that the files here are the ones recorded, not that
another machine rebuilds the same bytes: the render depends on
`rsvg-convert` and cairo, and the PNG bytes on Python's zlib, so the
versions above are part of the record.

## Files

| File | SHA-256 |
| --- | --- |
| `video-off.svg` | `a2e53dcae00b37cbb7fb75373f28fa6b7c455b8b5e992cc620e3890dde80a178` |
| `video-off-96.png` | `ea78a3732874f75f64cef2ae3d653502ebf5c54a475057faf09e29588c4e0c50` |
| `compose.py` | `1d0756847d1f703abc179f6ef83a297b2d1e5dc0c39d4648bfadb8df73af06a5` |
| `not-running.png` | `df81c2b394827da8306f7ff48aa1064518ffacc5764a25b7f152cd184f874b70` |

## Inputs

`assets/icon/garim-256.png`, SHA-256 `d8d020e9f99d452f9921684ec67fa7ed8c6fb219fbea873190d880a440fef758`

## Attributes

`.gitattributes` turns off line-ending conversion for this folder, so a
checkout on any system has the bytes hashed here.

| File | SHA-256 |
| --- | --- |
| `.gitattributes` | `123e682b733379b73311c410bbbf4217ec43524f8362f19dd8c5e503e14bb460` |

# Sources of the app icon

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

## Derived files

Every other picture here is an area-averaged downscale of the source's
decoded pixels, cropped to the tile and nothing else: `export.py` crops
the decoded picture to the bounding box of alpha >= 128, pads it to a
square with transparent pixels, and makes each size from that square by
a premultiplied area average in exact integer arithmetic (its doc
comment has the details). Nothing is redrawn. From the repository root,
with `<scratch>` any directory outside it:

    sips -s format png assets/icon/garim-source.webp --out <scratch>/garim-source.png
    python3 assets/icon/export.py <scratch>/garim-source.png --iconset <scratch>/Garim.iconset
    iconutil -c icns <scratch>/Garim.iconset -o assets/icon/Garim.icns

The first decodes the WebP with ImageIO of macOS 26.6.2 (build 25G83).
The second, run with Python 3.15.0 (zlib 1.2.12), writes beside itself
`garim-1024.png`, `garim-<n>.png` for `n` in 16, 20, 24, 32, 40, 48, 64
and 256, and `garim.ico` (those eight sizes; the 256 entry is
`garim-256.png`'s bytes), and writes the ten PNGs of the macOS iconset.
`Garim.icns` has the margin placement: the tile covers 824 of every
1024 pixels of the canvas, centred, the rest transparent. Edit the
source and run the three commands again; do not edit a render by hand.

The hashes prove that the files here are the ones recorded, not that
another machine rebuilds the same bytes: the decoded pixels of a lossy
WebP depend on the decoder, the PNG bytes on Python's zlib, and the
`.icns` on `iconutil`, so the versions above are part of the record.

| File | SHA-256 |
| --- | --- |
| `garim-source.webp` | `2ea6987edcf3267fafdbbbf3cce70696b8af1d5e5e80f7ffc48cec0a3fd4ce6f` |
| `export.py` | `7cd2410394436d2ba8caaffb326c53dfd59a05a212ffd3537c219166e604386d` |
| `garim-1024.png` | `a838b7f1309d1ee106c88847c1d68daec4238b663dab6a89f71fc70c1b5eb0c5` |
| `garim-16.png` | `c9963c93d39980d3a71186265b92151163b94c50e0184d10146b16015f29e2fe` |
| `garim-20.png` | `f4ec4ab86436614a2dc900b3524a2bc71c355034b3eba2c3c2550b9410b0d7df` |
| `garim-24.png` | `e6bd93d8693de33e3a66757d8f357a52482d3dbec1ff911afa1cd69b332fdeab` |
| `garim-32.png` | `440a21c90f0a7097f835ba47606ff939a879a05675d99aff37e9598c30f0367b` |
| `garim-40.png` | `e96c38ff5858952841c73054996f8093be857e513d73dab0c44f4f0f0a300c14` |
| `garim-48.png` | `f531bca97056ee9b32e381c2417ffa85252bbe67393382d05006fffea833b68d` |
| `garim-64.png` | `5231f6dac48c3c93044bd3817da896636def8ba5229a5c61ad58a797df6ee968` |
| `garim-256.png` | `d8d020e9f99d452f9921684ec67fa7ed8c6fb219fbea873190d880a440fef758` |
| `garim.ico` | `8226e010145985195856cad85cbfeb6942c09c907154cdc0c5e4d319ee641d49` |
| `Garim.icns` | `bbaedebddde6dec06320f41847203df5b01394f99201707a371a482de30781c9` |

## Attributes

`.gitattributes` turns off line-ending conversion for this folder, so a
checkout on any system has the bytes hashed here.

| File | SHA-256 |
| --- | --- |
| `.gitattributes` | `1ca079f3e7c99aa2c4793590ce0a08626af784e0d64fda89a601025ab5f51ea3` |

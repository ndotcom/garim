# Sources of the cover artwork

## Emoji (`emoji/`)

Six files from Noto Emoji, https://github.com/googlefonts/noto-emoji, at
commit `99701e07d3d1fe1bdbcdb14964547f0fd592966f`, folder `2D/svg/`,
copied byte for byte. Each was fetched from

    https://raw.githubusercontent.com/googlefonts/noto-emoji/99701e07d3d1fe1bdbcdb14964547f0fd592966f/2D/svg/<file>

`emoji/LICENSE` is that folder's own `LICENSE` (`2D/svg/LICENSE`, the
Apache License 2.0 notice, "Copyright 2013 Google, Inc."), unmodified.
The folder has no `NOTICE` file. That notice is not the licence text
itself, so `emoji/LICENSE-2.0.txt` is the Apache License 2.0, verbatim,
from https://www.apache.org/licenses/LICENSE-2.0.txt (its appendix keeps
the placeholder `Copyright [yyyy] [name of copyright owner]`).

| File | Emoji | SHA-256 |
| --- | --- | --- |
| `emoji/emoji_u1f600.svg` | U+1F600 grinning face | `544b36625a90af0b952ead586044d76c00b47e112200533b9b5439c163152d66` |
| `emoji/emoji_u1f602.svg` | U+1F602 face with tears of joy | `b553c8c7d447edbd684c436bdf49208ab142f3fc7004eb98fbe8ab6dc68451ab` |
| `emoji/emoji_u1f60e.svg` | U+1F60E smiling face with sunglasses | `98f1d7f1406ee3ab299a93586be1de0b0987bcbf946fabed082d96699e27e2a8` |
| `emoji/emoji_u1f431.svg` | U+1F431 cat face | `fbb19611e927d40ff0188f5d4da8457e8d83faeb18a3adc66d91cb5ef17f2f1c` |
| `emoji/emoji_u1f436.svg` | U+1F436 dog face | `bed8ea61ae55ed250eb9c843f7e6a6557998ffaa342b20496464ce713b4b5f69` |
| `emoji/emoji_u1f43c.svg` | U+1F43C panda | `45d6fb0bc07b52aa9d10dfd7988927704d467989ebab6dcf0979a775ebf346a7` |
| `emoji/LICENSE` | | `611ceab36dae96644ca84e8ace6873821790192bf6f73b0d0624a21b24b4b332` |
| `emoji/LICENSE-2.0.txt` | | `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30` |

## Mask (`mask/`)

`mask/mask.svg` is the source drawing, made for Garim (no third-party
origin).

| File | SHA-256 |
| --- | --- |
| `mask/mask.svg` | `98dcd937dd28e287d5442749733f33663668a1f5c2cf6122ed74f612ac5e0970` |

## Rendered PNGs

Every PNG is rendered from the SVG beside it with

    rsvg-convert -w 512 -h 512 <name>.svg -o <name>.png

using `rsvg-convert version 2.63.2` (cairo 1.18.6). The PNGs of the emoji
are the Apache-2.0 files in object form; the PNG of the mask is the
project's own drawing.

| File | SHA-256 |
| --- | --- |
| `emoji/emoji_u1f600.png` | `88468796eebe1679bf29ffc97822da175d7695224210035afdf8a242a15ccc82` |
| `emoji/emoji_u1f602.png` | `27f63514c1196f253120e1cdf8b7c935d1dc352cec6e01675a1fddedcda17902` |
| `emoji/emoji_u1f60e.png` | `4def2d945fd2f4ec66ff52510332b3da48d5aaaa450a844a42c89ce2279f16fb` |
| `emoji/emoji_u1f431.png` | `dcc215e75e51a8f4475f51eb0a1f42b7241e26a97a435daf64ed5130d251313e` |
| `emoji/emoji_u1f436.png` | `65c4190afb21890de2fa614610e2a48d42668a03f834d08597b4f8ce9bd26716` |
| `emoji/emoji_u1f43c.png` | `27e5ec8363b8470be7f9e70f6ba29cc5cf1fe59d6e13db59211e2800f400cae1` |
| `mask/mask.png` | `b6eea3f05a2ab8ea4b9b08f98f543aded586980e0496cfa0d22917bf4e891e51` |

The licence of the rendering tool (LGPL-2.1-or-later) does not reach the
PNGs: the FSF's GPL FAQ, "In what cases is the output of a GPL program
covered by the GPL too?"
(https://www.gnu.org/licenses/gpl-faq.html#WhatCaseIsOutputGPL), says
"The output of a program is not, in general, covered by the copyright on
the code of the program." That entry was read on 2026-12-01 from the
web.archive.org copy,
https://web.archive.org/web/20261130032101/http://www.gnu.org/licenses/gpl-faq.html,
because www.gnu.org refused the connection that day.

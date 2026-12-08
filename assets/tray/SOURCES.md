# Sources of the tray glyphs

The four glyphs of `docs/ui-spec.md` section 3, under the project's
licence (GPL-3.0-or-later). The camera is made for Garim (no
third-party origin). Each is one colour, black, with alpha, so the tray
can tint it. The three masks are a health mask with two ear loops, drawn
as plain geometry and made for Garim: their path coordinates were
written on 2026-12-08 in a development session, by the project's coding
assistant (Claude) to the maintainer's choice among sketches; they trace
no image and use no pixel of another file. The subject is the project's
own (`docs/design/design-system-research.md`, 2026-11-29: "**Mask
silhouette**: a rounded trapezoid body with two ear-loop arcs, drawn on
a 16 px grid."). The masks share one outline.

| Glyph | State |
| --- | --- |
| `camera` | Normal camera in use (also while a bare face is sent) |
| `mask-dot` | Setup needed |
| `mask-solid` | Face covered |
| `mask-hollow` | Resting |

## Sources

Drawn on a 16-unit grid (viewBox `0 0 16 16`), fill `#000` only.

| File | SHA-256 |
| --- | --- |
| `camera.svg` | `9e49f09c13b6811973764bf6d8171e2b0e303268f4721ad82e56969292f430ba` |
| `mask-dot.svg` | `1d8d6f4b93574d2ad833c6f575212a9949de3d636ee6d10adaf7bbc4d82fea31` |
| `mask-solid.svg` | `3fe95dcadfe328247a48cbc502bb15d8e3c84d1933d27a41bb34c10986dac4fc` |
| `mask-hollow.svg` | `2c9578202c2062c378fe9b8bdc907c5c7674829e472a6a986f6b95940edaa1d1` |

## Rendered PNGs

Every PNG is rendered from the SVG of the same name, for `n` in 16, 20,
24, 32 and 44, with

    rsvg-convert -w <n> -h <n> <name>.svg -o <name>-<n>.png

using `rsvg-convert version 2.63.2` (cairo 1.18.6). Edit the SVG and
re-render; do not edit a PNG by hand. The body's sides lie on whole
units and are crisp at 16 and 32 px; the loops' arms are crisp at 32 px;
the hollow's inner edge, the slopes, the arcs and the lens's diagonals
are anti-aliased.

| File | SHA-256 |
| --- | --- |
| `camera-16.png` | `74876f21364a787fb812a9be35730658291f1f7dcecc18e118cb093fa578f5de` |
| `camera-20.png` | `9ec751e737c856fba1e07fdd192b64d52fe4fea358433de45115022066be4580` |
| `camera-24.png` | `2981f758a33f9035e2755564ecabcad676d3950ab4d737a83b59cdf963ce22dd` |
| `camera-32.png` | `519dd43f031db4c0252acbbc3ed14116c5ed9604bfc5ce7daf609a6650bb22b3` |
| `camera-44.png` | `2c4c4336e1f3c073193ca4f5f78bd423208a79c0f8267f681c6d85564a128236` |
| `mask-dot-16.png` | `e28de47e27db94649358d9f149af6c55f805fedd33506dc899710cabde613bbb` |
| `mask-dot-20.png` | `7f3e72ffc3b2c92747c91f69ce40d5ebcdc56c967954f40d3650bd296bdd633e` |
| `mask-dot-24.png` | `1b45883abc73f0ab1343f1761a0aaceffef3907218c55b30413bd7a319332b07` |
| `mask-dot-32.png` | `bc756967ba06430d094a60a276e419504ed0e3376a1f269a30f3d6a3a597d6a2` |
| `mask-dot-44.png` | `50b55b95103e9d640968cc4b89db448d84d2f1ae438bdaac9570ee76eaada18e` |
| `mask-solid-16.png` | `7fec3f7d852f65b840f39b5643d050e44bfa0fc56913a69634b1d8a834025005` |
| `mask-solid-20.png` | `b604c614a298a1b1d866384007df6a442a49af3cadd0b31c82abc45a16a4aeff` |
| `mask-solid-24.png` | `6146fa8d3ca18384003dc6ad5b35545fd98f2dfb427a11f52780bcfd67cf7383` |
| `mask-solid-32.png` | `8f18e854d062e72a530fb074a7ab1b641f6c9b195e22d2dccedd827ba799120f` |
| `mask-solid-44.png` | `ad52661d1d42ef37991be54b3fe8357bd17994bd2852c98edb258bcb0773930c` |
| `mask-hollow-16.png` | `2434ba0485dc2633bbc119914ba7cbc79256dd0ed64c96626d87899371843205` |
| `mask-hollow-20.png` | `9a6b7490a9e550650538751e6526401bcffb1734788c573c5d3df9ce46226fe4` |
| `mask-hollow-24.png` | `f84f3f0d7231ae68ab1e4a4553c33480653f5831941351ffa8ac6cc4ea10155e` |
| `mask-hollow-32.png` | `ce84cf11ea558e9246427e56f4bdeddfdccfbc57b284091d38bfc7d66891af9c` |
| `mask-hollow-44.png` | `15d4cb7073b73ebb54a714e30826d4d61d6d22fa23d7bb123176bcfb912a8421` |

The licence of the rendering tool (LGPL-2.1-or-later) does not reach the
PNGs; the reasoning and its source are in `assets/covers/SOURCES.md`,
section "Rendered PNGs".

## Attributes

`.gitattributes` turns off line-ending conversion for this folder, so a
checkout on any system has the bytes hashed here.

| File | SHA-256 |
| --- | --- |
| `.gitattributes` | `45dac5e4b35baecf867dde903c72dc4432e98685abaf3d8f9fc00d25a0a9c240` |

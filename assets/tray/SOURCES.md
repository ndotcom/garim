# Sources of the tray glyphs

The four glyphs of `docs/ui-spec.md` section 3, made for Garim (no
third-party origin), under the project's licence (GPL-3.0-or-later).
Each is one colour, black, with alpha, so the tray can tint it; the
masks simplify the idea of `assets/covers/mask/mask.svg` and share one
outline.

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
| `mask-dot.svg` | `da2f8e665bdb08879ea81a7b4a3d291409db4bc39fc7b9d5252ce2df7bcbee0d` |
| `mask-solid.svg` | `993e845d62562a8072fac83e2c61fb8a372c002a90212f7c49d2b5b196577939` |
| `mask-hollow.svg` | `2c3cd042728ddde48be6b50d5a24d83c8938b04150a7201975c8fb3202d87d84` |

## Rendered PNGs

Every PNG is rendered from the SVG of the same name, for `n` in 16, 20,
24, 32 and 44, with

    rsvg-convert -w <n> -h <n> <name>.svg -o <name>-<n>.png

using `rsvg-convert version 2.63.2` (cairo 1.18.6). Edit the SVG and
re-render; do not edit a PNG by hand. Curves and the lens's diagonals
are anti-aliased at every size; straight edges are crisp at 16 and 32 px.

| File | SHA-256 |
| --- | --- |
| `camera-16.png` | `74876f21364a787fb812a9be35730658291f1f7dcecc18e118cb093fa578f5de` |
| `camera-20.png` | `9ec751e737c856fba1e07fdd192b64d52fe4fea358433de45115022066be4580` |
| `camera-24.png` | `2981f758a33f9035e2755564ecabcad676d3950ab4d737a83b59cdf963ce22dd` |
| `camera-32.png` | `519dd43f031db4c0252acbbc3ed14116c5ed9604bfc5ce7daf609a6650bb22b3` |
| `camera-44.png` | `2c4c4336e1f3c073193ca4f5f78bd423208a79c0f8267f681c6d85564a128236` |
| `mask-dot-16.png` | `eded46be40487060675b88728ad295cc414341100dde4fb19aa4c8734ed88b53` |
| `mask-dot-20.png` | `a911e8863ef7beb308985e327d1c5b736851bc8b14f13c17d6af8a4384174e7b` |
| `mask-dot-24.png` | `e9fcc9d592a10fa8f8a22841fe613090f97408640520920f0208d0598bdbffb6` |
| `mask-dot-32.png` | `c875912ccb771336f7d84ccf78460b3f1adfb7d565a2516c905070bdf6e6a7e4` |
| `mask-dot-44.png` | `3ec61eeeb36e50b69ec440893c083b3be85ce7b6554a8b87c3fa8f26efc0cf10` |
| `mask-solid-16.png` | `ec08bca81d84821e0234158e2aa358fc59a0ebdd80b5e56af0ea8fa43c0a7323` |
| `mask-solid-20.png` | `1d2a9c65975581ff1220fddee2f163e1afdf98a83498210c67d58b35e8e4c5fe` |
| `mask-solid-24.png` | `59f48aa5bcfda731a3c542dddaf2372b558577f513705315b9e2b5c34fa7d873` |
| `mask-solid-32.png` | `2aee12b9c3b803d93b963d2560d788f9c8202a369d275670a304b3cdeac5487f` |
| `mask-solid-44.png` | `11b344db28c62fd79ab36996658d59c8a0283b05ed15217852b38e7e844a5ff0` |
| `mask-hollow-16.png` | `720e0ea24b98df7998259d569458398418566f86ce95525c11109bbf40643fac` |
| `mask-hollow-20.png` | `c38273044605f97e7f23916e1d0930b34aeb815e04c02832f20a171dc8dfc222` |
| `mask-hollow-24.png` | `d1aac13f82f41e194bc16ac38941cd7b420158f076307db372dda8578bbe7ced` |
| `mask-hollow-32.png` | `1b69f41e841dcbc3951d0bfbc46c721179c490ba88a078ea0ddc6907d46c447c` |
| `mask-hollow-44.png` | `3820950e1450149fcb15917d34284f2c6af380f693112f7f7a0a3598280ed8ae` |

The licence of the rendering tool (LGPL-2.1-or-later) does not reach the
PNGs; the reasoning and its source are in `assets/covers/SOURCES.md`,
section "Rendered PNGs".

## Attributes

`.gitattributes` turns off line-ending conversion for this folder, so a
checkout on any system has the bytes hashed here.

| File | SHA-256 |
| --- | --- |
| `.gitattributes` | `45dac5e4b35baecf867dde903c72dc4432e98685abaf3d8f9fc00d25a0a9c240` |

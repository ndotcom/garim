# Cover artwork

Drawn over the opaque fill of a face's cover region when the cover is
마스크 or 이모지 (`docs/ui-spec.md` section 4, ADR-0015). The fill is what
covers; the artwork only decorates it.

Every PNG is 512×512 RGBA, rendered from the SVG beside it with the
command in `SOURCES.md`. Edit the SVG and re-render the PNG; do not edit
a PNG by hand.

## Mask (`mask/`)

`mask.svg` was drawn for Garim and is part of the project, under its
licence (GPL-3.0-or-later); it does not come from a third party. It is
greys only, and the six mask colours are applied when drawing, not kept
as six files. The tint reads each grey `g` per channel against the chosen
colour `c`: `#808080` (128) is the colour itself, lighter greys mix
toward white (`c + (255 − c)·(g − 128)/127`) and darker greys toward black
(`c·g/128`); alpha is the silhouette. On 블랙 the darker greys barely
show, so the drawing carries its shape with highlights and an outline
lighter than the base; on 흰색 the lighter greys barely show, so a thin
darker line runs inside the outline.

## Emoji (`emoji/`)

Six SVG files from Noto Emoji, Apache-2.0, unmodified, with that
folder's `LICENSE` notice and the full licence text in
`LICENSE-2.0.txt`; commit and hashes are in `SOURCES.md`. The pictures
have transparent margins of different widths (as little as 5 px), so
drawing code must not assume a margin.

| File | Emoji |
| --- | --- |
| `emoji_u1f600` | grinning face |
| `emoji_u1f602` | face with tears of joy |
| `emoji_u1f60e` | smiling face with sunglasses |
| `emoji_u1f431` | cat face |
| `emoji_u1f436` | dog face |
| `emoji_u1f43c` | panda |

# Default backgrounds

Offered when 배경 is set to 이미지 (`docs/ui-spec.md` section 4.4): three
of the five photographs in `photos/`, then six flat scenes drawn for Garim.

## Photographs

`photos/*.jpg`, 1920×1080, all CC0 1.0. Sources, authors and hashes are in
`photos/SOURCES.md`. The list starts with 거실 (`living-room.jpg`), which
is the image used the first time someone chooses 이미지. Three of them are
compiled into the application (`living-room.jpg`, `sea.jpg`, `lake.jpg`);
two are not, `bookshelf.jpg` and `lounge.jpg`, held out until the
maintainer decides (legible text behind the user; `photos/SOURCES.md`).

## Drawn scenes

They were drawn for Garim and are part of the project, under its licence
(GPL-3.0-or-later); they do not come from a third party.

| File | Name in the UI (ko) |
| --- | --- |
| `living` | 거실 |
| `study` | 서재 |
| `cafe` | 카페 |
| `hills` | 언덕 |
| `sky` | 하늘 |
| `studio` | 스튜디오 |

Each scene has an `.svg` source (388×218 user units, 16:9) and a
1280×720 `.png` rendered from it. Edit the SVG and re-render the PNG;
do not edit the PNG by hand.

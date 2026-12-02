# Photo backgrounds: sources and licences

Five photographs, all dedicated to the public domain under CC0 1.0
(https://creativecommons.org/publicdomain/zero/1.0/). CC0 needs no
attribution; the authors are named here anyway.

Each file is the 1920 px rendition served by Wikimedia Commons, cropped to
16:9 (1920×1080) and re-encoded as JPEG without metadata. Licence, author
and the hash of the original were read from the Commons API
(`prop=imageinfo`, `extmetadata`) on 2026-11-29.

| File | Name in the UI (ko) | Commons file page | Author | Licence on Commons | SHA-1 of the original on Commons |
| --- | --- | --- | --- | --- | --- |
| `living-room.jpg` | 거실 | https://commons.wikimedia.org/wiki/File:Living_room_(Unsplash).jpg | Jarosław Ceborski | CC0 | `33b21386bc5c01b398e239bf868b63ddb43446b7` |
| `bookshelf.jpg` | 서재 | https://commons.wikimedia.org/wiki/File:Bookshelf_and_blue_couch_(Unsplash).jpg | Ben Garratt | CC0 | `0cad603c53a32216c52c188e5a91e4e1f4ed9f66` |
| `lounge.jpg` | 라운지 | https://commons.wikimedia.org/wiki/File:Take_a_seat_(Unsplash).jpg | Sabri Tuzcu | CC0 | `d448c413c81b6664878c228df19456cc5b6deb5d` |
| `sea.jpg` | 바다 | https://commons.wikimedia.org/wiki/File:Sea_horizon_in_Corona_Del_Mar_(Unsplash).jpg | Austin Neill | CC0 | `41b0bf3931367b52d3f7ca01ff6a019a5c4322f1` |
| `lake.jpg` | 호수 | https://commons.wikimedia.org/wiki/File:Dokkadeltaet_nord_i_Randsfjorden.jpg | Øyvind Holmstad | CC0 | `0ac5cbde268297d4520be40897a7f5a6c1824e05` |

Notes on provenance:

- The first four were published on Unsplash before 5 June 2017, when
  Unsplash still released photos under CC0, and were copied to Commons
  with that licence (dates on Commons: 2016-09-09 to 2017-05-03). Commons
  keeps them in a hidden "Images from Unsplash (review needed)" category:
  the licence has not been individually reviewed there. If Commons ever
  removes one, remove it here too.
- `lake.jpg` is the photographer's own upload to Commons.
- `living-room.jpg` is compiled into the application as the first default
  of 배경 이미지 (`crates/garim-app/src/artwork.rs`), so its record is kept
  in full. Read from the Commons API on 2026-12-02: source
  https://unsplash.com/photos/jn7uVeCdf6U; date on Commons 2017-05-03,
  which is before Unsplash's change of licence on 5 June 2017; uploaded
  to Commons on 2017-09-03 with the `Unsplash` template, which states
  that the picture "was published prior to 5 June 2017 under the
  Creative Commons CC0 1.0 Universal Public Domain Dedication"; Commons'
  own licence review is still pending (the "review needed" category
  above; no review has passed or failed). SHA-1 of the file in this
  repository (cropped and re-encoded, so it differs from Commons'):
  `86f9cd8f1c16fae49c048a82c158616766bc58d1`. If the review fails or Commons removes the picture,
  the default becomes `lake.jpg` and this file is removed.
- No people are visible in any of the five. `lounge.jpg` shows a small
  decorative sign with a printed quotation at the lower right.

Rules for adding a photo: the licence must be CC0 (or another licence that
allows redistribution under GPL-3.0-or-later), stated on the source page
itself; no recognisable people, no logos; a row here and in
`THIRD_PARTY.md`. Unsplash (after June 2017), Pexels and Pixabay licences
are not CC0 and do not qualify.

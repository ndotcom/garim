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
- Three of the five are compiled into the application as defaults of
  배경 이미지 (`crates/garim-app/src/artwork.rs`), with the six drawn
  scenes of `../README.md`: `living-room.jpg` (the first default),
  `sea.jpg` and `lake.jpg`. Because they are compiled in, their record is
  kept in full below.
- NOT compiled in, held out until the maintainer decides (legible text
  behind the user): `bookshelf.jpg` (a book's front cover with a legible
  title) and `lounge.jpg` (a sign with a printed quotation, about a tenth
  of the frame's width, lower right). `lounge.jpg`'s record below is kept
  as it was written.
- `living-room.jpg`. Read from the Commons API on 2026-12-02: source
  https://unsplash.com/photos/jn7uVeCdf6U; date on Commons 2017-05-03,
  which is before Unsplash's change of licence on 5 June 2017; uploaded
  to Commons on 2017-09-03 with the `Unsplash` template, which states
  that the picture "was published prior to 5 June 2017 under the
  Creative Commons CC0 1.0 Universal Public Domain Dedication"; Commons'
  own licence review is still pending (the "review needed" category
  above; no review has passed or failed). SHA-1 of the file in this
  repository (cropped and re-encoded, so it differs from Commons'):
  `86f9cd8f1c16fae49c048a82c158616766bc58d1`. If the review fails or
  Commons removes the picture, the default becomes `lake.jpg` and this
  file is removed. Accepted by the maintainer on 2026-12-15 on this
  evidence (Commons' CC0 tag read from the API, the date before 5 June
  2017, the `Unsplash` template's sentence), Commons' own review still
  pending. No capture shows licence wording on the photo's own page, so
  the rule below is met by the maintainer's acceptance, not as written.
- `lounge.jpg` (not compiled in). Read from the Commons API on 2026-12-11
  17:07 UTC: source https://unsplash.com/photos/mn7WovAjoPo; date on
  Commons 2017-01-20; uploaded to Commons on 2017-08-16 with the
  `Unsplash` template; Commons' licence review is pending. SHA-1 of the
  file in this repository: `6a16164c9eee109b00fbea1d0d3449a3eb52784e`.
- `sea.jpg`. Read from the Commons API on 2026-12-11 17:07 UTC: source
  https://unsplash.com/photos/zciUmoL1GKo; date on Commons 2017-01-25;
  uploaded to Commons on 2017-08-25 with the `Unsplash` template; Commons'
  licence review is pending. SHA-1 of the file in this repository:
  `93340ea7092f0b08ca754e82bbf21cca85f30e45`. If the review fails or
  Commons removes the picture, this file is removed. Accepted by the
  maintainer on 2026-12-15 on this evidence (Commons' CC0 tag read from
  the API, the date before 5 June 2017, the `Unsplash` template's
  sentence), Commons' own review still pending. No capture shows licence
  wording on the photo's own page, so the rule below is met by the
  maintainer's acceptance, not as written.
- `lake.jpg`. Read from the Commons API on 2026-12-11 17:07 UTC: the
  author's own work (`{{own}}`, `{{self|cc-zero}}`), dated and uploaded by
  the author on 2011-11-30; no `Unsplash` template and no review category.
  SHA-1 of the file in this repository:
  `62a47dfacb014adf3ca3675c329fe5cc79b55720`.
- Independent evidence of the Unsplash dates, from the Wayback Machine,
  opened 2026-12-11 17:08-17:13 UTC:
  - `lounge.jpg`: a capture of the photo's own Unsplash page dated
    2017-04-29
    (https://web.archive.org/web/20170429061947/https://unsplash.com/photos/mn7WovAjoPo),
    whose page data states `created_at` 2017-01-20.
  - `sea.jpg`: captures dated 2017-04-25 and 2017-04-28
    (https://web.archive.org/web/20170425050345/https://unsplash.com/photos/zciUmoL1GKo),
    `created_at` 2017-01-25.
  - `living-room.jpg`: the earliest capture, dated 2017-06-24
    (https://web.archive.org/web/20170624064705/https://unsplash.com/photos/jn7uVeCdf6U),
    is Unsplash's own page stating `created_at` 2017-05-03, which agrees
    with Commons. No snapshot taken before 2017-06-05 exists for
    `living-room.jpg`, so its date rests on Unsplash's own data as
    archived 19 days after that day.
  - The opened captures of the photo pages were searched for licence
    wording ("CC0", "Creative Commons", "Free to use", "license",
    "Free"): the only hits were in user biographies and a page script,
    none about the photo's licence.
  - Not read: Unsplash's own API, which refused the requests (HTTP 403);
    and a capture of Unsplash's licence page dated 2017-05-02
    (https://web.archive.org/web/20170502220910/https://unsplash.com/license).
    The licence of that time is attested here by Commons' `Unsplash`
    template.
- No people are visible in any of the five (looked at again on
  2026-12-12: no person in any of them).

Rules for adding a photo: the licence must be CC0 (or another licence that
allows redistribution under GPL-3.0-or-later), stated on the source page
itself; no recognisable people, no logos; a row here and in
`THIRD_PARTY.md`. Unsplash (after June 2017), Pexels and Pixabay licences
are not CC0 and do not qualify.

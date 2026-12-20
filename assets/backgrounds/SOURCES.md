# Sources of the default backgrounds

The 24 JPEG files here are Garim's default backgrounds. They were
generated on 2026-12-20 with OpenAI's image generation through Codex's
built-in image tool (codex-cli 0.160.0, the version the three Codex
session records of that day state), signed in with the maintainer's
personal ChatGPT Pro plan (the maintainer's statement, 2026-12-20).
An AI coding agent wrote the prompts on the maintainer's request, and
Codex passed them to the image tool and may have reworded them; no
person wrote or edited a prompt, and no person changed a picture. They
are generated images, not photographs and not drawings.

The maintainer contributes them to Garim under the project's licence,
GPL-3.0-or-later; each file is licensed under it
to the extent that the file is subject to copyright,
and this record claims none beyond that.
The pictures may not be subject to copyright (U.S. Copyright Office,
88 Fed. Reg. 16190, 2023; other jurisdictions not examined here: see
ADR-0031). OpenAI's terms assign to the user OpenAI's rights in the
output, if any. These terms, and the documents they require, set
no condition on distributing the output that conflicts with
GPL-3.0-or-later; the terms do forbid representing output as
human-generated, which is why no file name, name in the UI or licence
line here calls a picture a photograph or a drawing. They also say
that output may not be unique: another user may receive a similar
picture, and neither the terms nor the licence cover a picture that
resembles someone else's work; hence the visual check below.

The sentences of the terms relied on here, in full: "We hereby assign
to you all our right, title, and interest, if any, in and to Output.";
"output may not be unique and other users may receive similar output
from our Services."; and, among what users may not do, "Represent that
Output was human-generated when it was not." (OpenAI, Terms of Use, the
terms for individuals, covering "ChatGPT, DALL·E, and OpenAI’s other
services for individuals", Effective: January 1, 2026,
https://openai.com/policies/row-terms-of-use/)

These terms were read at that address on 2026-12-20;
`https://openai.com/policies/terms-of-use/`, the address the
application icon's record cites, served the same text that day and
names the address above as its canonical one.

The Terms of Use require compliance with OpenAI's Sharing & Publication
Policy (https://openai.com/policies/sharing-publication-policy/,
"Updated: November 14, 2022") and Usage Policies
(https://openai.com/policies/usage-policies/, "Effective: December 17,
2026"), and include the Service Terms
(https://openai.com/policies/service-terms/, "Updated: December 14,
2026"); all three were read at source on 2026-12-20. None sets a
condition on redistributing a generated image, and none has a sentence
on images' provenance metadata or watermarks; the Service Terms'
sentence that output of code generation features may be subject to
third-party licences concerns code, not pictures. The Sharing &
Publication Policy, for posting to social media, livestreaming and
demonstrations, asks the user to "Manually review each generation
before sharing or while streaming.", to "Attribute the content to your
name or your company." and to "Indicate that the content is
AI-generated in a way no user could reasonably miss or
misunderstand."; its other conditions are for publishing written
content created with the OpenAI API. Bundling pictures in an
application is none of those uses; this record and the row in
`THIRD_PARTY.md` say that the pictures are generated and who
contributes them, and the application's licence screen says that they
are generated.

Provenance: each original is a 1672 x 941 PNG, kept by the maintainer
outside the repository. Each carries a C2PA manifest naming the
software agent "ChatGPT", version "gpt-image", with the digital source
type "trainedAlgorithmicMedia" (read from the PNG's `caBX` chunk by its
text fields on 2026-12-20, not with a C2PA validator). The files here
carry no C2PA: their only APP marker is APP0 (JFIF), because
re-encoding breaks the manifest's hash binding. OpenAI states that its
images may also carry an invisible SynthID watermark, which the files
here may keep.

## How the files here were made

Each file was made from its original by commands, not by hand: the
bottom source row was dropped (1672 x 940, which is 16:9), the rest was
scaled to 1280 x 720 with a Lanczos filter, and the result was encoded
as a baseline JPEG, quality 88, 4:2:0 chroma subsampling, optimised
Huffman tables, with no metadata. Nothing else was cropped or changed.
The commands, with ffmpeg 9.0.2 and libjpeg-turbo 3.2.0:

    ffmpeg -i <original>.png -vf "crop=1672:940:0:0,scale=1280:720:flags=lanczos+accurate_rnd+full_chroma_int,format=rgb24" <scratch>/<stem>.png
    cjpeg -quality 88 -sample 2x2 -optimize -outfile <stem>.jpg <scratch>/<stem>.png

The hashes prove that the files here are the ones recorded, not that
another machine rebuilds the same bytes: the scaled pixels depend on
ffmpeg and the JPEG bytes on libjpeg-turbo, so the versions above are
part of the record.

## Files

The names and the order of these pictures in the UI are in the UI specification.

| File | SHA-256 of the bundled file | SHA-256 of the original |
| --- | --- | --- |
| `warm-living.jpg` | `a79f7157bed80d649d75eebf956695cd85486f5843405bb647859341c6185beb` | `1f8547509984a8af987c2b02a4b796a20234e733ba930acbca38c3f6cf892c2f` |
| `cool-living.jpg` | `7b31e5231d44ce57a38a922321767917b0f0a1822fce798333f24a9c482435fd` | `80810394df88d82c01b9ab3c9442cf3a4a7a5607aa0549a7498c9b1a75be9829` |
| `warm-desk.jpg` | `070a64cccb90c0b3446c91c1648ec5429cc6c09a4700026fb118cfcd69487477` | `ed0741895740f1ffd6986acac8d4fd89b43096e66aba96527a20f3adbeeda618` |
| `blue-desk.jpg` | `ac8e9b9db529271da80b4db4b5566db18e2f0316e2b3895be2a56b6e8d7ebc54` | `c587c572d42e0f78303be6e934fddd049570e5daccd34f590c7fb60e8ba8b793` |
| `warm-cafe.jpg` | `9c6fb6bf1d3565efb74ac80956725350e311db78df1fdcb4f8028f1dd7b5ee96` | `bce477860d8384d96d23d93c0ea975bb29a563d0cb27adf786d07ae27e4ad6f0` |
| `arch-cafe.jpg` | `bfa638cee27a81f0641e8c3b8e4d412f2fa2e426b2e681650f60fec913020649` | `4f6a2224eeeb8e28b8a60420c47f70f9fa4afada167ac3e16e75a52eba249d96` |
| `forest-window.jpg` | `362b965c785b7956dbb1294316b8b31e752fddf3c82c2088d57236e8bb22bae2` | `9d10314bb9f9ea5928b4b21a55eef1d6c742b46d1c9f2b69df8c8fce5d3bd3b5` |
| `misty-lake.jpg` | `d030ba33eb1c6f87e28f69508de62c320e5efbd3ce92ea8f7048dc2a5c54934a` | `29480a29bb2f449e39d7f54207ff9b23ae998909d93c49c29e9350048739072c` |
| `hanok-day.jpg` | `6c3d10eaf4f78bae36d0fa7a6e91f6698e55192a4d70990430c82370541dbaf4` | `703ce1042a8c626d7ce29203d8e31496d16b87a0e1052c3e9be7cef560374769` |
| `hanok-dusk.jpg` | `2bd2a0876fbb1d7ae8a07eb13306ff359b74fa3805f0a89f35611208696fb272` | `2f6201340fae1ca1921185fe67e97614dca28d84c2f71d1cec78a8894f2349d4` |
| `cream-wall.jpg` | `a007af5ccaab68ae58cdf62335138152728be1545756291e4109557e2963e69d` | `64a5e8496b012d525490946195ef1f0bdca29003b149074ef00048f8896c5d56` |
| `green-wall.jpg` | `7cfb4af9182980b06f637430d365186cebf3473cfe52eec27fddfd939ffa6cea` | `1878a3781ddcc9467b36a4cf2931f32e5cd52a538e7accb5af74ff42d85aeb43` |
| `blush-room.jpg` | `5ea437ef996245bbd9c14033aa734669655a597e7f43136046df7e2bb8681650` | `198e9cad57f9369be8e351b673c08b03d1125bf933afd6901596200c5213f9c4` |
| `lilac-lake.jpg` | `17d0574f7f22b87a0a4182978255b73adf49486ccf62152e9faf7ab4fc5651d3` | `8811b29dd805bc05c3d201f87111f47154592e5cae780471a16a0bfcdaf6f2b6` |
| `flat-coral.jpg` | `adbf75be677a66af877e1849bb1beea328aad899bfa3aa7b38c1bb0d4c5fa612` | `db63d60ee9b5cdf612d0d1faea609bdd0000cb2ba3e8fb0932cd591f94532540` |
| `flat-blue.jpg` | `a329a17c7bfc722aedb6461cc7aaeda2644cd8c6328e02775dfb04f4a2fb884e` | `1398bcd47b7115e33d877a112cb5af67bb7b6527b1e252298ce4b4645465a6e5` |
| `night-amber.jpg` | `84fd0d44d4407dee0b6edd59a9e9185901a7c3296b9f79524ec637ed84fd6144` | `dcd682b8de7e3ac5c3d65f4373e465f34e04b877b98718e8368a62b5c3a7e2fa` |
| `night-violet.jpg` | `25bdf3a0eb987ab9deceb2a5e003380c23737eb313c2899ff6b056193f3a74dd` | `e5aa01085e11e8d72c74341afdc0c08862a9b6b891bc592ac876faa938f6c2be` |
| `pastel-glow.jpg` | `76223f4f0857dc0cfaf7ed25b21d9ecbad6ea814918e2495ec07f9161ac70b5c` | `f7d700a06fe6c6c6a372139954dba81b1823f4d92b352a77d4b022c92f507b64` |
| `layered-waves.jpg` | `dc7ffc77545fece25e0dd24fba3b5a8547109b7d5268f2278682a64c8a39f5ba` | `54a0b0873529c2a2b7b4e0834f6039096b64b4a712b435512628aaea6f200495` |
| `low-poly-room.jpg` | `956839dd3276446f749d3faf7e45f20934e6d412abd05afa28a2787f6e7ff7a9` | `22746bc3d1c621a660124fe7e5c646e193081f2c92b5516728c68330f4bc2e14` |
| `pixel-room.jpg` | `ca02cc14f25570646568c6edc14552b8cffa86d5506d34a9fb7c4746eed1894a` | `2e5679bb876943bdcbafcaa7a81ca735f5b481595d001cd115004e397945930e` |
| `space-window.jpg` | `9280bacb1dabab8865ff34775ec9ffc91b170cbcc3fc4290bd82f8072e504485` | `6a900955c5326e6d1fce24b32c38c50ab7c1350fde515c1280a98e294c08ee95` |
| `underwater-window.jpg` | `8a04c92d2745e6bff16f08d0056271dddd365f75deb757a2339d52062dcf98a1` | `0b03c34d629892aa8aa2f9a068da6a6269f1e9c516d963dda68019b21b1b46c5` |

## Prompts

Each prompt is given as Codex reported passing it to the image tool;
the tool calls' arguments were not recorded, so the prompts could not
be checked against the calls themselves. Words of style in a prompt
(watercolour, painterly, illustration, pixel-art, paper-cut) name a
look asked of the tool; no picture was painted or drawn.

Twenty-one of the pictures come from one run whose prompts share one
common body. The prompt of each of them is that body, a line break,
and the picture's own "Scene and style" line. The common body:

```text
Asset type: landscape virtual background for a webcam app.
Composition: an empty room or scene viewed straight on from seated webcam height, level camera. Keep the middle and lower middle calm, uncluttered and low in contrast, where a person's head and shoulders will cover the background; do not depict that person. Put detail toward the edges and top. Soft, slightly out of focus, evenly lit.
Avoid: people; faces of any kind; portraits; wall photos; statues; dolls; masks; mannequins; animals; figurines; faces on screens or posters; readable text; letters; numbers; logos; brand names; book titles; signs; clocks with numerals; screens with content; flags; copies of known artworks; recognisable landmarks or products; watermark. Do not imitate any named artist, studio or franchise.
```

The other three prompts are given in full under their files.

### `warm-living.jpg`

Full prompt:

```text
Create one webcam virtual-background image, style photo-living, variant a. Photorealistic bright living room with a warm ivory plaster wall, a small pale linen sofa edge at the far left, leafy plants toward the far right, and soft daylight. The picture is an empty room viewed straight on from seated webcam height, level camera, no strong perspective tilt. Keep the middle and lower middle calm, uncluttered, and low contrast because a video-call participant's head and shoulders will cover that area. Place visual detail toward the edges and top. Soft, slightly out of focus, evenly lit. Output 16:9 landscape at the largest native landscape resolution this tool offers; preserve exact 16:9. No people and no faces of any kind: no portraits, wall photos, statues, dolls, masks, mannequins, animals, figurines, or faces on screens or posters. No readable text, letters, numbers, logos, brand names, book titles, signs, clocks with numerals, screens with content, flags, copies of known artworks, recognizable landmarks or products. Do not imitate any named artist, studio, or franchise. No watermarks. Save only at the tool's default location; do not copy files elsewhere.
```

### `cool-living.jpg`

```text
Scene and style: Photorealistic bright living room in cool grey-blue and pale ash wood, a partial slate-blue sofa at one edge, a simple floor lamp and green houseplants at the perimeter. Fresh daylight, furniture and palette distinct from a warm living room, spacious pale cool wall through the centre.
```

### `warm-desk.jpg`

```text
Scene and style: Photorealistic tidy home office in warm ivory and natural oak, shelves near the edges holding plain ceramic objects and books with completely blank spines, a simple desk lamp at an edge. Gentle daylight, understated open wall in the centre.
```

### `blue-desk.jpg`

Full prompt:

```text
Asset type: landscape virtual background for a webcam app. Composition: an empty room viewed straight on from seated webcam height, level camera. Keep the middle and lower middle calm, uncluttered and low in contrast, where a person's head and shoulders will cover the background; do not depict that person. Put detail toward the edges and top. Soft, slightly out of focus, evenly lit. The whole image is clean to every corner: no marks, stamps, smudges, signatures or artefacts in any corner. Avoid: people; faces of any kind; portraits; wall photos; statues; dolls; masks; mannequins; animals; figurines; readable text; letters; numbers; logos; brand names; book titles; signs; clocks with numerals; screens with content; flags; copies of known artworks; recognisable landmarks or products; watermark. Furniture and lamps are generic, invented designs that resemble no specific commercial product. Do not imitate any named artist, studio or franchise.

Scene and style: Photorealistic tidy home office in dusty blue and pale grey. At one outer edge a built-in wooden wall shelf painted pale grey with plain closed boxes, ceramic vases and books with completely blank spines; at the other edge a simple desk corner with a small table lamp that has a plain cylindrical fabric shade on a round ceramic base. Cool diffuse daylight, a broad quiet pale-blue central wall.
```

### `warm-cafe.jpg`

```text
Scene and style: Photorealistic quiet cafe corner with honey-coloured wood, warm cream plaster, a partial upholstered bench and a small plain table toward the edges. Warm diffuse light and softly blurred depth, clear quiet centre. No menus or signage.
```

### `arch-cafe.jpg`

```text
Scene and style: Photorealistic quiet cafe corner with muted olive upholstery, pale stone surfaces and a softly rounded plaster alcove, a partial circular table toward an edge. Warm diffused pendant glow from above, softly blurred background and tranquil uncluttered centre, distinct from a honey-wood cafe. No menus or signage.
```

### `forest-window.jpg`

```text
Scene and style: Photorealistic empty interior with a broad window wall looking onto a tranquil green forest. Slender wooden window frames and leafy forest detail toward the edges and top, softly hazy trees in the centre, unobtrusive pale interior floor below. Gentle diffuse daylight.
```

### `misty-lake.jpg`

```text
Scene and style: Photorealistic open lake and softly layered hills landscape, viewed straight on from seated height at the lakeshore. Still pale blue water across the calm centre and lower middle, misty hills toward the upper part, a little shoreline greenery at the outer edges. Soft atmospheric depth and even overcast daylight.
```

### `hanok-day.jpg`

```text
Scene and style: Photorealistic calm Korean traditional room in daylight, wooden lattice doors with translucent paper, wooden floor, a low table and plain ceramic jar placed toward the edges. Natural warm wood and soft cream paper, calm open central space, softly diffused daylight.
```

### `hanok-dusk.jpg`

Full prompt:

```text
Asset type: landscape virtual background for a webcam app. Composition: an empty room viewed straight on from seated webcam height, level camera. Keep the middle and lower middle calm, uncluttered and low in contrast, where a person's head and shoulders will cover the background; do not depict that person. Put detail toward the edges and top. Soft, slightly out of focus, evenly lit. The whole image is clean to every corner: no marks, stamps, smudges, signatures or artefacts in any corner. Avoid: people; faces of any kind; portraits; wall photos; statues; dolls; masks; mannequins; animals; figurines; readable text; letters; numbers; logos; brand names; book titles; signs; clocks with numerals; screens with content; flags; copies of known artworks; recognisable landmarks or products; watermark. Furniture and lamps are generic, invented designs that resemble no specific commercial product. Do not imitate any named artist, studio or franchise.

Scene and style: Painterly calm Korean traditional room in the evening, wooden lattice doors with paper, wooden floor, a low table and a plain ceramic jar at the edges. A paper floor lantern at one edge and a flowering branch in a vase at the other. Muted indigo twilight through the paper and a soft warm interior glow, loose subtle painted texture, broad calm centre.
```

### `cream-wall.jpg`

```text
Scene and style: Minimal studio interior with a plain warm beige wall, one simple leafy potted plant at an outer edge, and soft gradient daylight across the wall. Open empty centre and lower middle, subtle warm floor, restrained tonal variation.
```

### `green-wall.jpg`

```text
Scene and style: Minimal studio interior with a plain muted sage-green wall and one simple slender floor lamp at an outer edge, soft gradient light across the wall. Cool pale floor, empty low-contrast centre and lower middle. Distinct from a warm beige studio with a plant.
```

### `blush-room.jpg`

```text
Scene and style: Soft watercolour painting of a quiet interior in pale peach, cream and blush, translucent washes and delicate paper texture. A simple sofa edge and a potted plant at the perimeter, pale window light near the top, spacious softly washed centre.
```

### `lilac-lake.jpg`

```text
Scene and style: Soft watercolour landscape in pale blue, mint and lavender, translucent washes and delicate paper texture. A tranquil lake with hazy rolling hills near the top and faint foliage at the outer edges, broad softly washed open water through the centre and lower middle. Even gentle atmospheric light.
```

### `flat-coral.jpg`

```text
Scene and style: Flat vector-like illustration of a cosy empty room with a limited warm palette of cream, terracotta and muted ochre, simple rounded shapes. Sofa edge, plant and pendant light toward the edges and top. Broad calm cream wall and uncluttered lower centre, soft low-contrast forms.
```

### `flat-blue.jpg`

```text
Scene and style: Flat vector-like illustration of a cosy empty room with a limited cool pastel palette of powder blue, mint and lilac, simple geometric shapes. A partial rounded armchair and small plant at the edges with a plain hanging lamp near the top. Spacious pale-blue central wall, calm uncluttered lower centre and soft low-contrast forms.
```

### `night-amber.jpg`

```text
Scene and style: Photorealistic empty room at night in muted navy and warm amber, a large window revealing anonymous distant city lights as soft golden bokeh. Dark wood accents and a partial sofa at the edges, quiet low-contrast centre and lower middle. Gentle balanced ambient illumination, no signage or identifiable skyline.
```

### `night-violet.jpg`

```text
Scene and style: Photorealistic empty room at night in dusty plum and soft teal, a broad window with slim pale frames showing anonymous distant city lights as lavender and cool blue bokeh. A partial pale upholstered armchair and curtain edges at the perimeter. Quiet softly illuminated centre and lower middle, no signage or identifiable skyline, distinct from navy and amber night decor.
```

### `pastel-glow.jpg`

```text
Scene and style: An abstract scene made only of soft flowing colour gradients in pale lavender, blush and powder blue, no objects. Gentle colour movement near the edges and top, almost uniform luminous low-contrast centre and lower middle, smooth softly diffused transitions.
```

### `layered-waves.jpg`

```text
Scene and style: An abstract scene of softly layered paper-cut shapes in muted cream, sage and dusty blue, no depicted objects. Broad curved paper layers arranged mainly around the edges and top, gentle shallow shadows, large calm low-contrast central and lower-middle area. Soft even lighting and tactile matte paper.
```

### `low-poly-room.jpg`

```text
Scene and style: Low-poly 3D render of a cosy empty room in warm sand, muted rust and natural wood colours. Simple faceted sofa edge, angular potted plant and plain geometric lamp toward the perimeter. Broad quiet wall and open lower centre, softly diffused even lighting, subtle low-poly surfaces.
```

### `pixel-room.jpg`

```text
Scene and style: Pixel-art illustration of a cosy empty room in muted midnight blue, dusty mauve and warm cream. Deliberate visible pixel blocks, simple sofa edge, potted plant and plain lamp around the perimeter, warm softly graded illumination. Broad quiet central wall and uncluttered lower middle, low contrast and softly atmospheric while retaining pixel-art character.
```

### `space-window.jpg`

```text
Scene and style: Empty softly lit spaceship interior with a large rounded window looking out at stars and a softly coloured planet positioned toward an upper outer edge. Restrained pearl-grey interior, subtle lavender and blue light, broad calm central glass area and uncluttered lower middle. Playful original design with no characters, no control-screen content, no insignia.
```

### `underwater-window.jpg`

```text
Scene and style: Empty softly illuminated underwater observatory interior with a large rounded window looking into tranquil blue-green water, colourful coral without creatures around the outer edges and lower corners. Gentle filtered light from above, broad calm open-water centre and lower middle. Playful original design, no characters, no fish, no animals or faces, no control-screen content.
```

## Visual check

AI agents looked at each of the 24 pictures at full size on 2026-12-20
for a person or a face, legible text or a logo, and a recognisable
product, landmark or known artwork, and found none. The maintainer
chose the pictures, the two replacements included, and looked at them
at full size (the maintainer's statement, 2026-12-20). Two pictures were
regenerated after the agents' look: one whose furniture resembled
known products, and one with a mark in a corner.

All 24 pictures were run through Garim's pipeline as still clips on
2026-12-20 (22 with a measuring build, the two regenerated ones with
the build of main at f2263df7). One, `pixel-room.jpg`, draws a face
detection; none of the others does. A background is composed after
detection, so nothing follows from it.

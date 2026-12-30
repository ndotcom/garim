---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: []
informed: []
---

# Build the UI on SEED Design tokens with Pretendard and an orange accent

## Context and Problem Statement

Garim needs one visual system for its window, tray and notice card on
three operating systems. A first system drawn from scratch ("Pogeun") was
rejected by the owner after review: alignment and component quality were
not good enough. The UI is small (one window, three controls, one settings
list), so the cost of the system must stay small too.

## Decision Drivers

- Quality of the basics: alignment, spacing, type scale, component states.
- Korean typography first, with Latin in the same face.
- Licences that allow bundling in a GPL-3.0-or-later application (ADR-0001).
- The same look inside the window on every platform; native frames outside.

## Considered Options

1. Keep a system of our own ("Pogeun").
2. Adopt SEED Design (Danggeun Market) as the base, with Pretendard.
3. Follow each platform's native look (system fonts and controls).

## Decision Outcome

Chosen option: "Adopt SEED Design as the base, with Pretendard", because
it gives a complete, tested set of roles, scales and component metrics for
Korean UI at no design cost, under licences we can ship.

- Tokens and component metrics follow SEED Design 3.5.0: semantic colour
  roles, static type scale, spacing and radius scales
  (`design/tokens.json`, `design/components.css`).
- The typeface is Pretendard, weights 400, 500 and 700, bundled.
- One accent: SEED's brand role, #ff6600, for the main button, switches,
  radios, progress and selection ticks. Green keeps one meaning, "face
  covered".
- Karrot's logo, name and other brand assets are not used.
- The window frame is the operating system's (`docs/ui-spec.md` 4.3).

### Consequences

- Good, because spacing, type and states come from a system with public
  specifications instead of being invented per screen.
- Good, because Pretendard is bundled, so text metrics match on every
  platform and in the wireframes.
- Bad, because the look is close to Karrot's products; the accent has the
  same value as its signature colour. The owner accepted this.
- Bad, because white on the accent is 2.9:1 (3.99:1 on its pressed shade in
  light, 2.03:1 in dark; and, outside the accent, the unselected radio's
  ring, the pale swatches' edge and the segmented control's chosen state
  are below SC 1.4.11's 3:1 by the owner's choice of look, 2026-12-09); the accent is limited to
  the bold label of a screen's main button and to non-text marks.
- Bad, because three font files add about 4.7 MB to every package.
- License consequence: SEED Design is Apache-2.0; values taken from it are
  credited in `THIRD_PARTY.md`, and any SEED file copied later (icons)
  keeps its licence text and NOTICE. Pretendard is OFL-1.1 with a Reserved
  Font Name: the files are shipped unmodified with `OFL.txt`; a subset or
  converted file must be renamed. Neither licence conflicts with
  GPL-3.0-or-later distribution.

### Confirmation

- `design/tokens.json` is a copy of the design-system artifact's tokens
  file; a change to one is made in both.
- `THIRD_PARTY.md` lists SEED Design and Pretendard, and
  `assets/fonts/pretendard/README.md` records the upstream version and
  file hashes.
- When `garim-app` exists, a test loads the three font files and the
  release job checks that `OFL.txt` is in each package.

## Pros and Cons of the Options

### A system of our own

- Good, because the look would be unique.
- Bad, because it already failed review once and every component state
  would have to be designed and checked by hand.

### SEED Design with Pretendard

- Good, because roles, scales and metrics are documented and consistent.
- Good, because both licences allow bundling.
- Bad, because it was designed for phones; sizes are adapted to a 420 px
  desktop window and hover and focus come from its CSS, not its docs.

### Platform-native look

- Good, because the app would match each desktop.
- Bad, because egui has no native controls, so three looks would have to
  be imitated and tested, and Korean text would differ per platform.

## Amendment, 2026-12-14: the window's icons come from Lucide

**What is decided, and by whom.** The window's icons (the settings gear,
the help mark, the mark of a link that opens elsewhere, the back arrow, the
close cross, the chevrons, the globe) are Lucide's, in place of Garim's own
drawings of them. The maintainer, 2026-12-14, shown one picture of the gear,
the link mark and the help mark in Lucide and in SEED's icon set
(`daangn/seed-icon`, Apache-2.0, filled outlines): "Lucide 로 가자". SEED's
set has no mark for "opens elsewhere" (its nearest is a share mark), so with
it one glyph would have stayed Garim's own beside a second hand; Lucide has
every glyph the window needs. Garim's own marks stay where they carry
Garim's own meaning: the tick, its badge, the radio mark, the mask-shape
outlines and the tray glyphs.

**What is bundled.** Lucide's SVG files, unmodified, at its tag 1.91.0, in
`assets/icons/`, with Lucide's own `LICENSE` file whole (the ISC licence of
Lucide's contributors, and the MIT notice of the Feather project, Cole
Bemis, for the icons Lucide derived from it: the file lists them by name)
and a `SOURCES.md` giving, per file, its address at that tag and its
SHA-256, as `assets/covers/SOURCES.md` does for the emoji (ADR-0015 is the
precedent for a bundled third-party asset). Six files with the slice that
first draws them (`settings`, `circle-question-mark`, `external-link`,
`arrow-left`, `x`, `chevron-right`) and two with the slice that needs them
(`chevron-down`, `globe`); a test fails when a bundled file is not drawn.
Both licences allow bundling under GPL-3.0-or-later. `THIRD_PARTY.md` gains
the row, the layout in `CLAUDE.md` the folder, and the list of asset
licences that packaging requires the entry, in the change that adds the
files; the `license-auditor` reads that change.

**How they are drawn, and why not the other ways.** The files are embedded
at compile time. A small parser of Garim's own reads the closed subset
these files use (the path commands M, L, H, V, C, A in both cases, and
`circle`) when an icon is first drawn; each sub-path (one `d` can hold
several, and a file several paths) is painted as one stroke of a twelfth
of the icon's box (Lucide's 2 on its grid of 24), with a
filled circle of half that width at every open end and every join, which
gives Lucide's round caps and joins (the toolkit's strokes have neither).
The parser is total: a file outside the subset is an error, the icon is
not drawn, and a test over every bundled file fails; it never panics and
never guesses. It reads only files compiled into Garim. No crate is added.

Considered, and compared by pictures at 1x, 1.25x, 1.5x and 2x in both
themes (the UI lane, 2026-12-14):

- Lucide's official icon font, painted as text: what most applications on
  this toolkit and its neighbours do (`egui_phosphor`,
  `egui_material_icons`, iced's built-in icons). No parser at all. Lost: at
  1x and 1.25x its glyphs come out thinner, greyer and slightly smaller
  than strokes, faint in a 12 pt box, beside Garim's own marks, which are
  strokes of the same painter; it would bundle a font of about 1 MB (or a
  recorded subset) for eight glyphs; and Lucide's own documentation advises
  against its font beyond prototyping.
- An SVG renderer as a dependency (what Zed and Rerun do): lost on the
  dependency.
- Pictures rendered ahead and tinted: lost: soft at fractional scales.
- The geometry carried into the source by hand as data: lost: a hand
  translation has to be proven faithful, and the copied paths would carry
  Lucide's notice inside a source file; reading the unmodified files has
  neither cost.

Precedent for the chosen way, read at source by the UI lane's research
(they disagree with the font's and the renderer's users above; the
pictures decided for Garim): penumbra, an application on the same toolkit,
keeps path strings and parses a subset when it paints
(`alexanderalber/penumbra`, `crates/ui/src/icons.rs`, commit cbcf4d1: path
data on a grid of 24 painted as strokes, with a dot at each open end for
the round caps); gamut, another, draws a filled circle of half the stroke's
width at each open end (`dcervelli/gamut`, `src/ui/icon.rs`, commit
57fd3f9); Android's VectorDrawable keeps path strings and parses them at
run time (`libs/hwui/PathParser.cpp`).

**Sizes** are a look decision of the UI lane's, made from built pictures
and recorded in `docs/ui-spec.md` with the slice.

## Amendment, 2026-12-30: the typeface is Pretendard JP

The bundled face becomes Pretendard JP, the same project's superset of
Pretendard (release v1.3.9 for both; OFL-1.1; Reserved Font Name
"Pretendard JP"), in the same three weights, shipped unmodified under
upstream's file names with its `OFL.txt`. Why: Japanese (the maintainer's
decision of 2026-12-28 to widen the languages). Pretendard has kana and no
Han characters; Pretendard JP adds 7,723 code points, 7,492 of them Han
(7,138 in U+4E00..U+9FFF, the rest compatibility and extension
ideographs), among them every kanji of JIS X 0208 levels 1
and 2, and lacks none of Pretendard's.

Considered: (1) a chain of the two faces: both files shipped (15.9 MB of
fonts in all, against 11.2 MB for the swap; today 4.7), two reserved
names, and Japanese text would mix Pretendard's proportional brackets with
JP's Han: rejected; (2) a subset of JP holding only the added characters:
a modified font, which may not carry the reserved name, and a build step
for a font: rejected; (3) the system's Japanese face: its metrics differ
per system, which this ADR chose against: rejected.

What a user of the other languages sees: no change in the window's own
text. Every text of the eleven shipped languages on the three systems
(16,830 texts, at each of the nine text tokens: 151,470 layouts per set of
files) was laid out and rasterised with both sets through the window's own
text layout, at 1 and at 2 pixels per point: no glyph differs in place,
advance or pixels (the atlas pixels of 5,274 distinct pairs of character
and text token compared exactly; a control compares different glyphs'
crops and sees them differ, and every compared crop but 18 that are
empty in both sets holds ink),
and no text in size; the vertical metrics are identical in the three
weights. Placeables carried sample values; text the user's system
supplies was not part of it. In a NAME the user's system
supplies (a camera's, an application's): Han characters, which were drawn
as the missing-glyph box, are now drawn; and sixteen CJK bracket
characters (《》「」『』【】 and the like) are set in a full-width box in JP (the same drawing, measured for the
corner bracket: its advance 4.77 → 13.1 at one text size), so a name that
holds one is wider.

Cost: the fonts are about 11.2 MB in every package, in place of "about
4.7 MB" above (6.46 MB more in each binary). Making a fresh context, setting the
fonts and the first pass that lays out text, timed together (release
build, Apple M1, ten runs each, median): 0.35 ms with the old files,
0.44 ms with the new; that figure is three short lines: what grows as more glyphs are drawn (the atlas) is not
in it. Resident memory and the packages' sizes on release bundles were not
measured when this was written; the pull request that carries this
amendment says what was measured before it merged. "Text
metrics match on every platform and in the wireframes" still holds. The
licences screen and `THIRD_PARTY.md` name the face "Pretendard JP".
(Entered by the coordinator; the choice of the face is the maintainer's of
2026-12-28; wording to be reviewed by them.)

## More Information

- `docs/design/README.md`, `docs/ui-spec.md` (v5).
- `docs/design/design-system-research.md` (first round, superseded).
- SEED Design: https://seed-design.io, https://github.com/daangn/seed-design
- Pretendard: https://github.com/orioncactus/pretendard

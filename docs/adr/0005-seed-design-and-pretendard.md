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

## More Information

- `docs/design/README.md`, `docs/ui-spec.md` (v5).
- `docs/design/design-system-research.md` (first round, superseded).
- SEED Design: https://seed-design.io, https://github.com/daangn/seed-design
- Pretendard: https://github.com/orioncactus/pretendard

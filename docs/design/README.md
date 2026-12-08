# Garim visual design

Decision (2026-11-29, project owner): Garim's UI is built on
[SEED Design](https://seed-design.io) 3.5.0 by Danggeun Market Inc.
(Apache-2.0). This replaces the earlier "Pogeun" direction; the research
behind the first round is kept in `design-system-research.md` for
reference only.

Garim takes SEED's semantic colour roles, static type scale, spacing and
radius scales and component metrics, and adapts them to one small desktop
window. It does not use Karrot's logo or name.

## Where things live

| What | Where |
| --- | --- |
| Tokens (colours for light and dark, type, spacing, radius, shadow, sizes) | `design/tokens.json` |
| Reference CSS for the components (metrics as code) | `design/components.css` |
| UI typeface files and licence | `assets/fonts/pretendard/` |
| The decision and its licence consequences | `docs/adr/0005-seed-design-and-pretendard.md` |
| Brand book, component guidelines and live previews | The "가림 디자인 시스템" artifact; `design/tokens.json` is a copy of its tokens file |
| Wireframes drawn with the system | The "가림 UI 와이어프레임" canvas |
| Screens, copy and behaviour | `docs/ui-spec.md` |

`design/tokens.json` uses the design-system artifact's list format
(`{"tokens": [{"name", "value", "usage"}]}` per family), not the W3C DTCG
map format. Convert when generating code. Token names follow SEED's
(`bg-layer-default` is SEED's `bg.layer-default`).

## Summary of the system

- **Layout**: a 420×588 portrait window. Basement background, white blocks
  stacked with 8 px between them; the first block starts directly under
  the top bar, with no line between, and the last block fills to the
  window's bottom (the maintainer, 2026-12-08). One 16 px left edge for all content, the
  screen's main button full width at the bottom. No dividers between
  blocks and no card shadows; the one shadow is the floating notice card.
- **Colour**: neutral surfaces with one accent. Orange (`bg-brand-solid`
  #ff6600, SEED's brand role) marks what the user presses or has switched
  on: the screen's main button, switches, radios, step progress, selection
  ticks. Green (`fg-positive` #079171) means "face covered" and nothing
  else. Other filled buttons use `bg-neutral-solid` (#2a3038). Six mask
  colours are tokens of their own. Dark values are SEED's.
- **Type**: Pretendard (SIL OFL 1.1), weights 400/500/700, SEED sizes
  22/30, 18/24, 16/22, 14/19, 13/18, 12/16. Korean never breaks inside a
  word (`word-break: keep-all`).
- **State**: shown as a solid badge on the preview, not in the top bar; the
  top bar carries the app name.
- **Components**: top bar, action button (large 52, medium 40, small 36),
  segmented control, colour swatches, list rows with radio / switch /
  chevron, badge, callout, floating notice card, step progress.
- **Selection mark**: a tick, never a ring. In the centre of a colour
  swatch; as an orange badge with a white edge on the corner of an emoji
  tile or a background picture. The ring is for keyboard focus only.
- **Icons**: SEED monochrome icons (Apache-2.0) for general actions; four
  own state glyphs (camera, mask with dot, solid mask, hollow mask) used
  by the tray.
- **Window**: one design on every platform. No separate title bar; the top
  bar holds the window controls (the system's three buttons on macOS, a
  close button on Windows and Linux) and the window has 12 px corners
  (`docs/ui-spec.md` section 4.3).

## Writing

- Korean copy is 해요체, short, and phrased the way people talk; no
  translated-sounding sentences.
- Say what the user gets or has to do next. Do not advertise product
  virtues (for example on-device processing) in the UI.
- No full stop on buttons and headlines. Buttons name what happens.
- "Garim Camera" is never translated. Copy says "cover", never anonymity.
- First-run screens are labelled 1단계, 2단계, 3단계.

## Open items

- Pretendard covers Hangul and Latin. A glyph it lacks is drawn as a
  box until per-script fonts are chosen: eframe's `system_fonts`
  feature is off (ADR-0007), so there is no fall-back to a system font.
- **SEED icons are not in the repository yet.** When they are copied in,
  keep the Apache-2.0 licence text and list them in `THIRD_PARTY.md`.
- **The first-run illustration is not in the repository.** The figure in
  the wireframes was redrawn from an image supplied by the owner, who
  states it is under a free licence. Its source URL and licence name still
  have to be recorded, and the licence has to allow redistribution in a
  GPL repository (several free stock licences do not), before the file is
  added here.
- The accent stays SEED's #ff6600 (owner, 2026-11-29). White text on it is
  2.9:1; the owner accepted that for the label of a screen's main button,
  large or medium. Orange never carries body text.
- egui renders greyscale text; check 13 to 16 px Hangul on Windows at 100%
  scaling before freezing sizes.
- A high-contrast theme is required by the UI spec and is not designed yet.

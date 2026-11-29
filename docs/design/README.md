# Garim visual design: "Pogeun" (포근)

Decision (2026-11-29, project owner): of the three candidate directions in
`design-system-research.md` (Dambaek, Pogeun, Ttoryeot), Garim uses
**Pogeun**: roomy rounded surfaces, large type, white cards on a cool grey
page, mint as the colour of "covered", and soft tints taken from the chosen
mask colour.

## Where things live

| What | Where |
| --- | --- |
| Tokens (colours for light and dark, type, spacing, radius, shadow, sizes) | `design/tokens.json` |
| Brand book, component guidelines and live previews | The "가림 디자인 시스템" artifact; `design/tokens.json` is a copy of its tokens file |
| Wireframes drawn with the system | The "가림 UI 와이어프레임" canvas |
| Research behind the choice | `docs/design/design-system-research.md` |

`design/tokens.json` uses the design-system artifact's list format
(`{"tokens": [{"name", "value", "usage"}]}` per family), not the W3C DTCG
map format. Convert when generating code.

## Summary of the system

- **Type**: Wanted Sans for Korean and Latin (SIL OFL 1.1, no Reserved Font
  Name). Styles: display 24/32 700, title 18/26 700, body 15/22 400,
  label 15/22 600, caption 13/18 400. Nothing below 13 px.
- **Colour**: `bg-window` #F3F5F7, `bg-surface` #FFFFFF, `text-primary`
  #18212B, `accent` #0C7A62 (mint; text on it is white, 5.28:1). Dark theme
  values are in the tokens file. Mint means "working as intended" and is
  never used for an attention state.
- **Shape**: control height 40, first-run button 48, radii 8/12/16/20 and
  full pills, spacing on a 4 px grid.
- **Signature details**: mask-coloured swatches (always with a 1 px
  outline), four state glyphs readable in one colour, and the pleat stepper
  for first run.
- **Icons**: own state glyphs plus Phosphor (MIT).

## Open items

- Font files are not in the repository yet. Adding Wanted Sans (and its OFL
  licence text) is a new bundled asset and needs the owner's go-ahead and a
  row in `THIRD_PARTY.md`.
- egui renders greyscale text; check 13–15 px Hangul on Windows at 100%
  scaling before freezing sizes.
- The Pogeun layout needs more vertical room than a compact tool look; the
  main window is 820×392 logical px in the wireframes.
- A high-contrast theme is required by the UI spec; the "Ttoryeot" palette
  in the research file is the starting point.

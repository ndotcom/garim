# Garim visual design system: reference research and three directions

Research date: 2026-11-29. Scope: tray glyph + native menu, main window
(preview + Look panel), first run, settings, corner notice card
(`docs/ui-spec.md` draft v3). Toolkit: egui/eframe (0.37.0 is current; the
GitHub release page shows 15 October, year inferred as 2026 because 0.36.2
is dated 2026-09-08 in the changelog).

Conventions used below:

- **[V]** verified today against the cited primary source.
- **[3P]** from a third-party summary, not the owner's own documentation.
- **[R]** recalled from general knowledge, not re-verified today. Treat as a
  lead, not a fact.
- "px" means logical pixels (egui points). Contrast ratios are WCAG 2.x
  ratios computed with `contrast.py` (same folder as this file).
- We borrow principles and openly licensed tokens. We never copy trademarks,
  proprietary fonts, proprietary icon sets or product-specific artwork.

---

## 1. Landscape: what "clean and modern" means in late 2026

### 1.1 Movements (and whether a small utility should follow them)

| Movement | Evidence | For Garim |
| --- | --- | --- |
| "Calm" interfaces: fewer separators, dimmer navigation, warmer low-chroma grey | Linear "A calmer interface for a product in motion", 2026-03-12: principles "Don't compete for attention you haven't earned" and "Structure should be felt not seen"; palette moved from cool blue-ish to a warmer, less saturated grey, with a warning that too warm looks "muddy" [V] https://linear.app/now/behind-the-latest-design-refresh | Follow. This is the durable part of the current taste. |
| Monochrome, colour only for meaning | Vercel's machine-readable `design.md`: design in monochrome, colour only for meaning; shadows, glows, glass, gradients and textures rejected; motion off by default [V] https://vercel.com/design.md | Follow, softened (pure black/white is too stark for a friendly consumer tool). |
| Liquid Glass (Apple, macOS 26 Tahoe) | Legibility backlash on the Mac; macOS 27 adds a clear/tinted transparency control, more uniform refraction and improved contrast [3P] https://9to5mac.com/2026/06/09/macos-27-golden-gate-includes-these-changes-that-tahoe-critics-will-appreciate/ ; Raycast's 2026-05-14 rebuild uses it "in tasteful ways" only [V] https://www.raycast.com/blog/the-new-raycast | Do not follow. Not reproducible in egui, alien on Windows/Linux, and the owner is already walking it back. |
| Material 3 Expressive (springs, shape morphing, 35 shapes, variable-font emphasis) | [V, Wear OS guidance and codelab only] https://developer.android.com/design/ui/wear/guides/get-started/design-language | Do not follow the look (reads as Android). Borrow the tonal-palette method. |
| Tokens as a portable artefact | DTCG Format Module 2025.10, first stable version, 2025-10-28; a Community Group report, not a W3C Recommendation [V] https://www.w3.org/community/design-tokens/2025/10/28/design-tokens-specification-reaches-first-stable-version/ | Follow: keep one token file in DTCG shape. |
| Agent-readable design systems (`design.md`, `llms.txt`) | Vercel `design.md` [V]; SEED `llms.txt` [V] https://seed-design.io/llms.txt ; Wanted "agentic design system" Montage, March 2026 [3P] https://designcompass.org/en/2026/03/11/montage-wanteds-new-design-system/ | Useful for us: the token file doubles as the instruction for future UI work. |
| Variable fonts as default | egui gained a variations API in 0.34 (2026-03-26) [V]; Pretendard, Wanted Sans, SUIT, Geist, Inter all ship variable builds [V/R, see section 3] | Follow, after a Windows rendering test (section 4.2). |

Fads to avoid for a utility app: glass/blur on every surface; bento-grid
layouts; claymorphism; purple/blue "AI" gradients; neo-brutalist hard offset
shadows; near-black with a neon accent; cream + serif + terracotta; very large
radii on dense desktop controls; bouncy spring motion on state changes that
the user must trust (a status change should not wobble).

### 1.2 What each reference actually does

Numbers are given only where a primary source states them.

- **Linear** (proprietary). Theme generated from three inputs (base colour,
  accent colour, contrast) in a perceptually uniform space instead of 98
  hand-set variables; the contrast input also produces high-contrast themes
  [3P summary of Linear's earlier post] https://linear.app/now/how-we-redesigned-the-linear-ui .
  2026 refresh: dimmer sidebar, compact rounded tabs, smaller and fewer
  icons, softened separators [V]. No radius/size numbers are published.
- **Vercel Geist** (system proprietary; fonts OFL-1.1). Ten-step colour
  scales where each step has a job: 100/200/300 default/hover/active
  background, 400/500/600 default/hover/active border, 700/800 solid and
  hovered solid, 900 secondary text and icons, 1000 primary text and icons
  [V] https://vercel.com/geist/colors . Type styles are named by role and
  size (`text-heading-32`, `text-label-14`, `text-copy-14`, `text-button-14`);
  labels are single-line, copy has a higher line height [V]
  https://vercel.com/geist/typography . Hex values are not published as text.
- **Raycast** (proprietary). One focal element (the search bar) plus a
  bottom action bar that holds actions, toasts and titles; a compact mode;
  automatic contrast adjustment for custom themes [V]
  https://raycast.com/blog/a-fresh-look-and-feel . Rebuilt 2026-05-14 [V].
- **Apple HIG, macOS** (proprietary). Default text 13 pt, minimum 10 pt.
  Built-in styles: Large Title 26/32, Title 1 22/26, Title 2 17/22, Title 3
  15/20, Headline 13/16 bold, Body 13/16, Callout 12/15, Subheadline 11/14,
  Footnote and Captions 10/13 [V]
  https://developer.apple.com/design/human-interface-guidelines/typography .
- **Microsoft Fluent 2 / Windows 11** (design guidance free to follow; Segoe
  fonts not redistributable). Corner radius 4 px by default, 2 px for shapes
  under 32 px, 8 and 12 px for large components [V via search summary]
  https://fluent2.microsoft.design/shapes . Windows 11: 4 px for in-page
  controls, 8 px for top-level containers; body text 14/20 epx [V via search
  summary] https://learn.microsoft.com/windows/apps/design/signature-experiences/typography .
  Sizing: Standard aligns to 40x40 epx targets, Compact to 32x32 epx [V via
  search summary] https://learn.microsoft.com/en-us/windows/apps/design/style/spacing .
- **Material 3 Expressive** (Apache-2.0 tooling and icons). Deeper tonal
  palettes, shape library with morphing, token-driven spring motion, variable
  fonts [V, Wear OS docs]. The 2026 state of the main spec was not verified.
- **Radix Colors / Radix Themes / shadcn/ui** (MIT). Twelve-step scales with
  fixed jobs: 1 app background, 2 subtle background, 3/4/5 component
  background normal/hover/pressed-or-selected, 6 subtle border on
  non-interactive components, 7 border on interactive components, 8 stronger
  border and focus rings, 9 solid background, 10 hovered solid, 11
  low-contrast text, 12 high-contrast text. Steps 11 and 12 are guaranteed
  APCA Lc 60 and Lc 90 on step 2 of the same scale [V]
  https://www.radix-ui.com/colors/docs/palette-composition/understanding-the-scale .
  Licence MIT, copyright Modulz 2021-2022 and WorkOS 2022-present [V]
  https://github.com/radix-ui/colors/blob/main/LICENSE .
- **GitHub Primer** (MIT primitives [R]). Functional token names
  (`fg.default`, `fg.muted`, `bg.default`, `border.default`) and shipped
  colour-blind and high-contrast theme variants [R] https://primer.style .
- **IBM Carbon, Atlassian, Shopify Polaris, Stripe, Notion, Things 3,
  Arc/Dia, Tailwind Catalyst**: not re-verified today. From general
  knowledge [R]: Carbon's 2x grid and productive/expressive type sets;
  Atlassian's and Polaris's semantic token naming; Things 3's restraint (one
  blue accent, hierarchy by weight and whitespace, quiet check animations);
  Notion's near-monochrome page with colour only in content. None of them
  adds a principle the verified references above do not already give.
- **Toss TDS** (proprietary). The UI kit licence limits use to Apps in Toss;
  "using the UI Kit or any part of it in any other project, product, or
  service is prohibited" [V via search summary]
  https://developers-apps-in-toss.toss.im/design/prepare/figma-ui-license .
  Toss Product Sans is a proprietary typeface (Sandoll, later Idotype) [V]
  https://toss.im/tossfeed/article/beginning-of-tps . Reported on-screen blue
  #3182F6 [3P] is 3.71:1 on white (computed), below 4.5:1 for body text.
  Borrow the principles only: one message per screen, bold short headings,
  grey page with white cards, one primary action.
- **당근 SEED Design** (repository licence not verified). Published scales:
  radius 2/4/6/8/10/12/14/16/20/24/9999 px [V]
  https://seed-design.io/llms/foundations/radius.txt ; type t1..t14 =
  11/15, 12/16, 13/18, 14/19, 16/22, 18/24, 20/27, 22/30, 24/32, 26/35,
  28/38, 32/42, 40/52, 48/60 px with weights 400/500/700 [V]
  https://seed-design.io/llms/foundations/typography.txt ; grey scale light
  #ffffff #f7f8f9 #f3f4f5 #eeeff1 #dcdee3 #d1d3d8 #b0b3ba #868b94 #555d6d
  #2a3038 #1a1c20 and dark #000000 #16171b #1d2025 #2b2e35 #393d46 #5b606a
  #868b94 #b0b3ba #dcdee3 #e9eaec #f3f4f5 [V]
  https://seed-design.io/llms/foundations/color/palette.txt . Important for
  us: SEED uses the system font on iOS/Android/macOS and **Pretendard on
  Windows**, falling back to Malgun Gothic and Segoe UI [V]. Carrot-600
  #FF6600 is 2.94:1 on white (computed).
- **Wanted Montage** (March 2026; public opening announced) [3P]
  https://www.digitaltoday.co.kr/en/view/42843/wantedlab-to-open-agentic-design-system-montage-to-public .
  Single blue accent #0066FF over cool neutral greys, labels and lines built
  from transparency [3P]. Its typeface Wanted Sans is OFL-1.1 [V].
- **LINE Design System / LINE Seed**. LINE Seed is OFL-1.1 and covers Latin,
  Japanese, Korean, Traditional Chinese and Thai [V via search summary]
  https://github.com/line/seed . LDS token values not verified.
- **Kakao, Naver**: no public token documentation was verified today.

### 1.3 Small desktop utilities and camera tools

Observations about product UIs are from general knowledge [R] unless a
source is cited; screenshots were not inspected today.

| Product | What to learn |
| --- | --- |
| Hand Mirror, Camera Preview (macOS) | The whole product is "one click, see yourself, done". Frameless preview, no chrome, compact and friendly [3P] https://apps.apple.com/us/app/hand-mirror/id1502839586 . Garim's popover enhancement should be exactly this plus the state sentence. |
| CleanShot X | A small floating card in a screen corner after an action, with two or three hover actions and no sound [R]. Direct model for the normal-camera notice card. |
| Raycast | One focal element, a bottom action bar, and a compact mode [V]. Model for the main window: preview is the focal element, the state banner is the one line of truth. |
| Camo, Screen Studio, Loom | Preview-first layouts with a single side panel of grouped controls; settings appear as visual choices (thumbnails, swatches), not form rows [R]. |
| NVIDIA Broadcast 2.x | 2.0.0 "Revamped UI" and vertical layout; later releases shrank the top bar to enlarge the camera preview, improved high-contrast support (2.0.1) and added a light mode (2.2.0) [V] https://www.nvidia.com/en-gb/geforce/broadcasting/broadcast-app/release-notes/ . Lesson: preview size wins; ship light mode and high contrast from the start. |
| Elgato Camera Hub | Effects live in a separate tab next to camera controls [3P]. Tabs are acceptable only when the preview stays visible. |
| Rectangle, Stats, Ice (open source menu-bar tools) | Native menus first, settings in a plain grouped window, no branding inside the UI [R]. |
| Krisp | Compact widget with one large toggle and device pickers [R; no 2026 redesign verified]. |
| OBS (counter-example) | Dock-based, dense, every option visible, jargon labels. Correct for its audience, wrong for ours. |

Why the good ones feel polished (common factors): one focal element per
surface; state shown as a sentence, not a colour; controls are pictures of
the result (swatches, thumbnails); no in-app logo or marketing; instant
response under 100 ms; consistent optical alignment and one radius family.

---

## 2. Deliverable A: comparison table

| # | Reference | Borrow | Do not borrow | Licence / usage note | URL |
| --- | --- | --- | --- | --- | --- |
| 1 | Linear (2026-03 refresh) | The two principles; three-input theme (base, accent, contrast) that also yields a high-contrast theme; warm low-chroma grey; fewer separators | Keyboard-first density; Inter Display headings (no Hangul) | Proprietary; principles only | https://linear.app/now/behind-the-latest-design-refresh |
| 2 | Vercel Geist | Role-per-step colour scale; role-named type styles; "colour only for meaning"; motion off by default | Pure black/white starkness as the default theme | System proprietary; Geist fonts OFL-1.1 | https://vercel.com/geist/colors , https://vercel.com/design.md |
| 3 | Raycast | Focal element + bottom action bar; compact mode; auto contrast for themes | Liquid Glass; launcher paradigm | Proprietary | https://raycast.com/blog/a-fresh-look-and-feel |
| 4 | Apple HIG (macOS) | 13 pt default / 10 pt minimum; template tray glyphs; text style ladder | Liquid Glass; SF Pro and SF Symbols (Apple-platform-only licence [R]) | Guidance is free to follow; assets are not redistributable | https://developer.apple.com/design/human-interface-guidelines/typography |
| 5 | Fluent 2 / Windows 11 | 4 px control / 8 px container radius; 14/20 body; 32 and 40 epx target grids | Mica/Acrylic (not reproducible); Segoe fonts | Guidance free; Fluent System Icons MIT [V]; Segoe not redistributable [R] | https://fluent2.microsoft.design/shapes |
| 6 | Material 3 Expressive | Tonal-palette derivation; state-layer idea for hover/press | Springs, shape morphing, pill-everything | Material Symbols Apache-2.0 [V] | https://developer.android.com/design/ui/wear/guides/get-started/design-language |
| 7 | Radix Colors / Themes, shadcn/ui | 12-step semantics; APCA guarantees for steps 11/12; light/dark pairs | Web component look | MIT; values may be used directly with the notice | https://www.radix-ui.com/colors |
| 8 | GitHub Primer | Functional token names; colour-blind and high-contrast variants | GitHub look | MIT primitives [R] | https://primer.style |
| 9 | Things 3 | Hierarchy by weight and space; one accent; quiet confirmation animation | macOS-only idioms | Proprietary [R] | https://culturedcode.com/things/ |
| 10 | Toss TDS | One message per screen; bold short headings; grey page, white cards; one primary action; friendly sentence style | TDS components, Toss blue, Toss Product Sans | Proprietary; UI kit restricted to Apps in Toss | https://developers-apps-in-toss.toss.im/design/components |
| 11 | 당근 SEED Design | Published radius and type ladders; grey scale with dark pairs; Pretendard-on-Windows policy | Carrot orange, brand artwork | Docs public; repo licence not verified | https://seed-design.io |
| 12 | Wanted Montage / Wanted Sans | Transparency-based label and line colours; open Korean typeface | Wanted blue, components | Wanted Sans OFL-1.1, no Reserved Font Name [V] | https://github.com/wanteddev/wanted-sans |
| 13 | LINE LDS / LINE Seed | Friendly geometric Korean type as an option | LINE green | LINE Seed OFL-1.1 | https://github.com/line/seed |
| 14 | Hand Mirror, CleanShot X | Instant preview; corner card with two or three actions | Paid-feature upsell patterns | Proprietary | https://apps.apple.com/us/app/hand-mirror/id1502839586 |
| 15 | NVIDIA Broadcast 2.x, OBS | Preview-first; light mode and high contrast from day one. OBS as the counter-example | Gamer-dark styling; dock density | Proprietary / GPL-2.0-or-later (OBS) | https://www.nvidia.com/en-gb/geforce/broadcasting/broadcast-app/release-notes/ |
| 16 | Rerun viewer (`re_ui`) | Proof that egui can look designed: bundled Inter Medium, JSON design tokens, light and dark token sets, hot reload | Its data-tool density | MIT OR Apache-2.0 [R] | https://docs.rs/crate/re_ui/latest |

---

## 3. Open assets and licences

### 3.1 Licence compatibility summary (GPL-3.0-or-later application)

| Licence | Bundle? | Note |
| --- | --- | --- |
| SIL OFL 1.1 (fonts) | Yes | Font stays under OFL; ship the copyright notice and licence text; do not sell the font alone. A subset or converted file is a Modified Version and must not carry a Reserved Font Name. FSF treats OFL as a free licence for fonts [R; gnu.org was unreachable today]. |
| MIT, ISC | Yes | Keep the notice. |
| Apache-2.0 | Yes | One-way compatible with GPLv3 [R]; keep NOTICE if present. |
| CC0, public domain | Yes | |
| Remix Icon License v1.0 (January 2026) | **No** | Custom licence with field-of-use limits (no use as logo/brand identity, no competing library); section 9 names only permissive licences [V] https://github.com/Remix-Design/RemixIcon/blob/master/License . Not a free-software licence; do not bundle. Fedora already flags it [3P] https://bugzilla.redhat.com/show_bug.cgi?id=2390280 . |
| Apple SF Pro / SF Symbols, Segoe UI / Segoe Fluent Icons, Malgun Gothic, Apple SD Gothic Neo, Toss Product Sans | **No** | Not redistributable. They may be used at run time as system fallbacks only. |
| TDS Figma UI kit | **No** | Restricted to Apps in Toss [V]. |

### 3.2 UI fonts

| Font | Licence | Scripts | Variable | Size (bytes) | Notes |
| --- | --- | --- | --- | --- | --- |
| Pretendard 1.3.9 | OFL-1.1, **Reserved Font Name "Pretendard"**; also carries Source (Adobe), Inter and M PLUS 1 notices [V] | Hangul + Latin (Inter-based); 11,172 syllables [R] | Yes | Variable TTF 6,739,336; static OTF about 1,575,000 per weight; static TTF about 2,700,000 per weight [V, jsDelivr listing] | De facto Korean UI face; SEED uses it on Windows [V]. Pretendard Std (no Hangul) variable is 881,216 [V]. https://github.com/orioncactus/pretendard |
| Wanted Sans 1.0.3 | OFL-1.1, no Reserved Font Name [V] | Hangul (Source Han Sans based) + Latin; 7 weights | Yes | Variable TTF 4,669,352; static OTF about 1,350,000 per weight [V] | Slightly more geometric and friendly than Pretendard. https://github.com/wanteddev/wanted-sans |
| SUIT 2.x | OFL-1.1 [V]; RFN not checked | Hangul (Source Han Sans based) + Latin | Yes (TTF, WOFF2) [V] | not verified | Rounder terminals. https://github.com/sun-typeface/SUIT |
| Inter 4.1 | OFL-1.1, no Reserved Font Name in current licence [V] | Latin, Cyrillic, Greek; no Hangul | Yes (upright and italic files; `opsz` axis) [V] | not verified | Latin-only; Pretendard already embeds an Inter-derived Latin. https://github.com/rsms/inter |
| Geist 1.9.2 (Sans, Mono, Pixel, Serif) | OFL-1.1 [V]; RFN not verified | Latin; no Hangul | Yes | Geist-Variable.ttf 169,056; GeistMono-Variable.ttf 171,200 [V] | Crisp, slightly condensed. Needs a Korean partner. https://github.com/vercel/geist-font |
| IBM Plex Sans KR | OFL-1.1, Reserved Font Name "Plex" [V] | Hangul + Latin | not verified | not verified | Engineered, corporate tone. https://github.com/IBM/plex |
| Noto Sans KR / CJK | OFL-1.1 [R] | Full CJK | Yes [R] | about 10 MB variable [R, unverified] | Neutral; heaviest option; best as a system-fallback target, not as the brand face. |
| Spoqa Han Sans Neo | OFL-1.1 [R] | Hangul + Latin | No [R] | not verified | Maintenance status not verified. |
| Paperlogy | OFL per the Sandoll Cloud listing [3P] https://www.sandollcloud.com/free-font/21071/Paperlogy | Hangul + Latin, 9 weights | not verified | not verified | Presentation-oriented; primary licence file not verified. Not recommended until it is. |
| LINE Seed | OFL-1.1 [V via search] | Latin, KR, JP, TH, TC | not verified | not verified | Korean family has few weights [R]. |

Rendering on Windows: egui replaced `ab_glyph` with Skrifa + `vello_cpu` in
0.34.0 and enabled font hinting (PR #7694) [V]; 0.35.0 added `subpixel_binning`
and a configurable hinting target in `FontTweak` [V]. Rendering is greyscale;
LCD (ClearType-style) subpixel antialiasing is not mentioned in any 0.34 to
0.37 changelog entry and an old request (#2354) is still linked as open [V
that it is linked; current state unverified]. The PR author notes that
hinting makes horizontal strokes bolder and may justify a lighter weight [V].
Whether Pretendard's variable TTF carries useful hints is not verified, so
the static OTF/TTF and the variable file must be compared on a real Windows
machine at 100%, 125% and 150% scaling before the font is fixed.

### 3.3 Icon sets

| Set | Licence | Style | Notes |
| --- | --- | --- | --- |
| Lucide (npm `lucide-static` 1.84.0) | ISC; Feather-derived icons MIT (Cole Bemis) [V] | 24 px grid, 2 px stroke, round caps and joins [R] | Rust crate `lucide-icons` 1.83.0, MIT AND ISC, tracks upstream daily; only an `iced` feature, but the constants work with the font in egui [V] |
| Phosphor (`@phosphor-icons/web` 2.1.2) | MIT [V] | Six weights (thin, light, regular, bold, fill, duotone) [V, by font files] | TTF per weight about 450,000 to 570,000 bytes [V]. `egui-phosphor` 0.14.0 (2026-09-10), MIT OR Apache-2.0 [V] |
| Tabler Icons (webfont 3.53.0) | MIT [V] | 24 px grid, 2 px stroke; 1.5 and 1 px webfont variants; 5,509 outline + 1,054 filled [V] | Full TTF is 1,973,180 bytes; subset or use individual SVGs |
| Material Symbols | Apache-2.0 [V] | Outlined/Rounded/Sharp; variable axes FILL, wght 100-700, GRAD -50..200, opsz 20-48 [V] | Recognisably Google |
| Fluent System Icons | MIT, Microsoft 2020 [V] | Regular and Filled, multiple sizes | Recognisably Windows |
| Heroicons, Iconoir | MIT [R] | 1.5 px outline | Not re-verified |
| Remix Icon 4.9+ | Remix Icon License v1.0 | | **Do not use** (section 3.1) |

The four state glyphs and the mask silhouette are Garim's own drawings and
must not come from an icon set.

### 3.4 Colour systems and token formats

| Asset | Licence | Use |
| --- | --- | --- |
| Radix Colors | MIT [V] | Best documented step semantics; APCA guarantees; use as the model for our scales |
| Open Color, Tailwind colours, Primer primitives | MIT [R] | Alternative ready-made scales |
| Material Color Utilities (HCT tonal palettes) | Apache-2.0 [R] | Deriving tints of the six mask colours |
| SEED palette | docs public; licence not verified | Reference only |
| Geist colours | not published as values | Reference only |
| DTCG Format Module 2025.10 | W3C Community Group final report; stable; not a W3C standard [V] https://www.w3.org/community/reports/design-tokens/CG-FINAL-format-20251028/ | Token file format |
| Style Dictionary v5 | Apache-2.0 [R]; DTCG is its base format [3P] | Optional; it is a Node tool, so a Rust `const` module with a DTCG JSON export is simpler for this repository |

---

## 4. egui feasibility (0.34 to 0.37)

### 4.1 Capability table

| Need | Status | Detail |
| --- | --- | --- |
| Rounded corners | Easy | `CornerRadius` per corner; `epaint::RoundedRect` primitive and larger default radius in 0.37 (#8440, #8617) [V] |
| Shadows | Easy, limited | `epaint::Shadow` with offset, blur, spread, colour on frames, windows and popups [R]. One layer per frame; stack two frames for a two-layer shadow. No inner shadow |
| Custom fonts, CJK | Easy | `FontDefinitions` with fallback order per family; Korean IME improved in 0.35 (#7983, #8083); CJK line breaking fix in 0.37 (#8658) [V] |
| Variable fonts | Available since 0.34 | Variations API (#7859), preferred weight applied on load (#7790), variation glyph-cache fix (#8189), axes in `FontTweak` (#8258) [V]. Exact API for registering several weights from one file not verified |
| Hinting, subpixel | Greyscale + hinting | Section 3.2. Shaping via `harfrust` since 0.35 (#8031) [V] |
| System font fallback, colour emoji | New in 0.37 | `FontProvider` API with `egui_system_font_provider` (fontique) (#8512); `GlyphRasterizer` for colour emoji (#8490) [V]. Makes "other scripts fall back to system fonts" (ui-spec section 6) practical |
| Animation | Easy for simple tweens | `animate_bool`/`animate_value` helpers [R]; default animation time is 0.2 s since 0.35 (#8176) [V]; `egui_animation` 0.14.0 adds easing and collapse [V]. No timeline, no layout animation, no shared-element transitions |
| Backdrop blur, vibrancy, Mica | Hard | No built-in API. `window-vibrancy` works on a raw window handle (Windows acrylic/mica, macOS vibrancy; Linux depends on the compositor) [3P] https://github.com/tauri-apps/window-vibrancy ; transparent eframe windows have reported platform issues (#4446, #4451) [3P]. Design must not depend on it |
| Translucent / borderless windows | Possible, per-OS risk | Needed for the rounded notice card and popover. On Linux without a compositor the corners will not be transparent; fall back to square corners there |
| Custom title bar | Possible, not recommended | Costs native snapping, accessibility and per-OS behaviour. 0.36 syncs window chrome with the app theme [V]. Keep the native title bar; on macOS use a full-size content view with a transparent title bar [R] |
| Native menus, tray | Outside egui | `tray-icon` and `muda` crates [R]. The native menu cannot be styled; tokens apply only to Garim-drawn surfaces |
| Focus rings | Manual | egui draws a focus stroke on built-in widgets; custom-painted widgets (swatches, radio cards, segmented control) must draw their own 2 px ring and handle arrow keys |
| Accessibility | Good and improving | AccessKit always on since 0.34 (#7701); 0.37 adds `Response::accessible_name`, named containers, hidden invisible widgets, and kittest failures for unnamed inputs (#8589, #8604, #8607, #8621) [V] |
| Theming | Easy | `Visuals` per theme, follow-system preference [R]; per-widget style (0.34), `Classes` (0.35), experimental `StyleProvider` (0.37, feature-gated) [V]. Use plain `Visuals` + our own widgets; do not build on the experimental API yet |
| Right-to-left, complex scripts | Not verified | No BiDi or RTL layout entry in the 0.34 to 0.37 changelogs. Treat RTL as unsupported until tested |

### 4.2 Themes and kits

| Crate | Version (date) | Licence | Verdict |
| --- | --- | --- | --- |
| `catppuccin-egui` | 5.7.0 (2025-11-15) | MIT | Pastel palette, not our tone; a year old; useful only as an example of setting every `Visuals` field |
| `egui-aesthetix` | 0.2.4 (2024-08-07) | "non-standard" on crates.io | Stale and licence unclear. Do not use |
| `egui_cosmic` | not found | | Not verified to exist as a usable kit |
| `egui-phosphor` | 0.14.0 (2026-09-10) | MIT OR Apache-2.0 | Maintained; egui 0.37 support not verified |
| `lucide-icons` | 1.83.0 (2026-11-28) | MIT AND ISC | Constants only; pair with the Lucide TTF |
| `egui_flex` | 0.9.0 (2026-10-19) | MIT | Maintained (hello_egui); useful for wrapping button rows with long translations |
| `egui_taffy` | 0.16.0 (2026-10-22) | MIT | Maintained; grid/flex via taffy; heavier |
| `egui-notify` | 0.24.0 (2026-10-30) | MIT | In-window toasts only; the Garim notice card is a separate OS window, so this does not replace it |
| `egui_animation` | 0.14.0 (2026-10-19) | MIT, "experimental" | Small; easing functions |
| `re_ui` (Rerun) | tracks Rerun releases | MIT OR Apache-2.0 [R] | Reference implementation, not a dependency |

All of these would be new dependencies (ask first, per CLAUDE.md). The
recommended baseline needs none of them: a `theme` module with tokens, five
or six custom-painted widgets, and the icon font or SVGs.

What Rerun did to look designed [V, crate source summaries]: one bundled
face (Inter Medium) instead of egui's default; every colour from a token
file with separate light and dark sets; tokens applied to `egui::Style` in
one place; hot reload of tokens during development; its own icon set.

---

## 5. Accessibility constraints that shape the tokens

- **Text contrast** (WCAG 2.2 SC 1.4.3, AA): 4.5:1; 3:1 for large text
  (24 px regular or about 18.7 px bold and above). AAA (1.4.6) is 7:1 [R,
  standard figures].
- **Non-text contrast** (SC 1.4.11, AA): 3:1 for the visual information
  needed to identify a control and its state, and for meaningful graphics.
  Consequences: an input or unselected radio needs a 3:1 boundary or
  indicator; a selected segment needs a 3:1 cue, not just a slightly lighter
  pill; pale mask swatches need an outline.
- **Use of colour** (SC 1.4.1): state is never colour alone. The spec
  already requires four silhouettes plus a sentence.
- **Target size** (SC 2.5.8, AA): at least 24x24 CSS px, or equivalent
  spacing [V] https://www.w3.org/WAI/standards-guidelines/wcag/new-in-22/ .
  Desktop practice: Windows Compact 32x32 epx, Standard 40x40 epx [V via
  search]. Our floor: 28 px controls, 32 px rows, swatches in 32 px cells.
- **Focus** (SC 2.4.7 AA visible; 2.4.11 AA not obscured; 2.4.13 AAA
  appearance: at least a 2 px perimeter with 3:1 change) [V for levels].
  ui-spec 6.1 already demands 2 px at 3:1; all three directions use a 2 px
  ring with a 2 px gap.
- **APCA**: not part of WCAG 3. It was removed from the draft in 2023 and
  the September 2026 working draft still says the algorithm is undecided
  [3P] https://adrianroselli.com/2026/04/wcag3-contrast-as-of-april-2026.html .
  WCAG 2.x ratios stay normative. Use APCA only as a second opinion for dark
  themes, where WCAG 2 overstates contrast of mid-greys on near-black; Radix's
  Lc 60 (secondary text) and Lc 90 (primary text) targets are a sensible
  bar [V for the Radix targets].
- **Colour-blind safety**: success and warning must differ in lightness and
  shape (check vs triangle), not only hue; avoid red/green as the only
  pair; blue and orange are the safest pair [R]. Mask colours always show
  their name.
- **Dark-mode pitfalls**: pure black backgrounds cause halation with white
  text, so use #0E0E0E to #1E1E1C; shadows vanish, so raise surfaces by
  lightness and a 1 px border instead; saturated accents vibrate, so lighten
  and desaturate them; pale swatches glow and the black swatch disappears,
  so outline each swatch by rule, not by exception; the live preview is
  usually the brightest thing on screen, so give it a 1 px border and keep
  surrounding surfaces neutral; tray icons follow the taskbar or menu bar
  theme, which can differ from the app theme (Windows keeps separate system
  and app settings [R]).
- **Motion**: nothing loops; nothing moves more than 8 px; all transitions
  collapse to 0 ms when the user asks for reduced motion (OS detection in
  egui on native is not verified; provide the in-app setting regardless).
- **Text scaling**: ui-spec 6.1 requires an in-app size setting; all sizes
  below are tokens multiplied by one scale factor (0.9, 1.0, 1.15, 1.3).

---

## 6. Deliverable B: three directions

Shared by all three (the product's own vocabulary):

- **Mask swatch colours** (UI chips; render colours belong to
  `garim-render`): white `#F2F3F4`, beige `#E2CFB5`, pink `#F3BFCB`, blue
  `#4C7FD6`, sky blue `#A7D4F2`, black `#26282B`. Against a white surface
  they measure 1.11, 1.52, 1.60, 3.95, 1.57 and 14.78:1; against a dark
  surface `#1E1E1C` 15.03, 10.99, 10.44, 4.23, 10.61 and 1.13:1. Therefore
  every swatch always carries a 1 px outline in `border.strong`, and the
  selected one adds a ring, a check mark and its name (ui-spec 5.4).
- **Mask silhouette**: a rounded trapezoid body with two ear-loop arcs,
  drawn on a 16 px grid. The four state glyphs (camera, mask with dot, solid
  mask, hollow mask) are the same drawings in the tray, the banner, the
  notice card and first run.
- **State colour is secondary**: glyph + sentence carry state; colour only
  reinforces it.
- Sizes are logical px; line heights are given as size/line.

### Direction 1: 담백 (Dambaek), "Quiet Tool"

**Concept.** A grey, native-feeling tool that gets out of the way: hairlines
instead of boxes, one muted steel blue for "selected", and the six masks as
the only real colour on screen.

**Typography.** Pretendard Variable for Korean and Latin (OFL-1.1, Reserved
Font Name "Pretendard"). One family, three weights.

| Role | Size/line | Weight |
| --- | --- | --- |
| Display (first-run headline) | 20/28 | 600 |
| Title (window section, banner sentence) | 16/22 | 600 |
| Body (default) | 14/20 | 400 |
| Label (buttons, segments, field labels) | 13/18 | 500 |
| Caption (secondary lines, captions) | 12/16 | 400 |

Letter spacing 0. Numbers tabular where they change in place.

**Colour tokens.**

| Token | Light | Dark |
| --- | --- | --- |
| `bg.window` | `#F5F5F4` | `#161615` |
| `bg.surface` | `#FFFFFF` | `#1E1E1C` |
| `bg.sunken` (tracks, hover) / dark `bg.raised` | `#ECECEA` | `#292927` |
| `border.subtle` (decorative hairline) | `#E2E2DF` | `#333330` |
| `border.strong` (control boundary) | `#878782` | `#7A7A74` |
| `text.primary` | `#1F1F1D` | `#EDEDEA` |
| `text.secondary` | `#5E5E5A` | `#A8A8A2` |
| `text.tertiary` (disabled, placeholder only) | `#8A8A85` | `#7C7C76` |
| `accent` | `#2F628F` | `#8DB8DE` |
| `accent.on` | `#FFFFFF` | `#10202E` |
| `accent.subtle` | `#E6EEF5` | `#1F2E3B` |
| `success` / `success.subtle` | `#2A7347` / `#E5F3EA` | `#6FC48D` / `#16291D` |
| `warning` / `warning.subtle` | `#9A5B00` / `#FBF0D9` | `#E3B25A` / `#33290F` |
| `danger` | `#B3362B` | `#F08A7E` |

Contrast, light: primary on surface 16.51, on window 15.13; secondary on
surface 6.51, on window 5.97, on sunken 5.51; tertiary on surface 3.47
(non-essential text only); `border.strong` on surface 3.61, on window 3.31,
on sunken 3.05; accent on surface 6.43, on window 5.90, on `accent.subtle`
5.49; white on accent 6.43; success on surface 5.77, on its subtle 5.04;
warning on surface 5.43, on its subtle 4.80; danger on surface 6.04.
Dark: primary on surface 14.23, on window 15.44; secondary on surface 6.99,
on raised 6.10; tertiary 3.98; `border.strong` on surface 3.87, on raised
3.38; accent on surface 7.99; `accent.on` on accent 7.92; accent on its
subtle 6.64; success 7.92 (7.27 on subtle); warning 8.57 (7.36 on subtle);
danger 6.87.

**Radius.** 4 (small chips, check boxes), 6 (buttons, inputs, segments), 8
(cards, banners, segmented track), 12 (notice card, popover), 9999 (dots).
Nested radius = outer radius minus padding.

**Spacing.** 4-px grid: 2, 4, 8, 12, 16, 24, 32. Control height 28; list
row 32; panel padding 16; gap between groups 24; window margin 16.

**Elevation.** None inside the window; structure comes from `bg.window`
versus `bg.surface` and `border.subtle` hairlines. Only the two floating
surfaces (notice card, popover) get a shadow: offset (0, 4), blur 16,
spread 0, black at 12% (light) or 40% (dark), plus a 1 px `border.subtle`.

**Icons.** Lucide (ISC, with MIT for Feather-derived icons), 16 px, drawn at
1.5 px stroke, `text.secondary` by default and `text.primary` on hover.

**Components.**

- Button: height 28, horizontal padding 12, radius 6, Label style. Primary
  = `accent` fill with `accent.on`. Secondary = `bg.surface` with 1 px
  `border.strong`. Ghost = text only, `bg.sunken` on hover. Pressed darkens
  the fill by 6%. One primary button per surface at most.
- Segmented control (가리는 방식): track `bg.sunken`, radius 8, height 30,
  2 px inset. Selected segment = `bg.surface`, radius 6, with a 1 px
  `border.strong` outline (3.05:1 against the track, which is what makes the
  state pass 1.4.11) and `text.primary`; others `text.secondary`. The weight
  does not change, so the layout does not shift.
- Radio card (가리는 범위, 얼굴을 못 찾을 때): `bg.surface`, 1 px
  `border.subtle`, radius 8, padding 12, with a 16 px radio ring in
  `border.strong` at the left. Selected: 1.5 px `accent` border,
  `accent.subtle` fill, filled radio in `accent`. Title in Body 500, helper
  in Caption.
- Swatch: a 28x20 mask silhouette in a 32x32 hit cell, 1 px `border.strong`
  outline. Selected: 2 px `accent` ring with a 2 px gap, a check inside
  (dark on pale masks, white on blue and black), and the colour name in
  Label beside the row.
- State banner: full-width strip, height 44, `bg.surface`, bottom hairline.
  Left: 16 px state glyph; state sentence in Title; secondary text in
  Caption. Right: "문제 해결" ghost button. Glyph tint: `success` when
  covered, `text.secondary` when resting, `warning` for the two attention
  states, which also switch the strip to `warning.subtle`.
- Inline banner (camera cannot open): `warning.subtle`, radius 8, 16 px
  triangle icon in `warning`, text in `text.primary` (14.60:1), one
  secondary button.
- Notice card: 320 wide, radius 12, `bg.surface`, padding 16, shadow as
  above. Neutral by rule (ui-spec 5.2): camera glyph in `text.secondary`,
  sentence in Body 600, explanation in Caption, one secondary button
  ("Garim Camera로 바꾸는 방법") and two ghost actions.
- Tray glyph: 16 px, 1.5 px stroke, round joins, single colour; the solid
  mask is filled, the hollow mask is outline only.

**Motion.** 120 ms ease-out for hover and press; 180 ms ease-out for the
segmented pill and banner changes; the notice card fades in over 180 ms
with a 4 px rise. No spring, no bounce.

**Signature detail.** The swatches are small masks, not circles, and the
same four glyphs appear on every surface. In an otherwise grey interface
the row of six masks is the only colour, so the product's vocabulary is the
decoration.

### Direction 2: 포근 (Pogeun), "Soft Friendly"

**Concept.** The roomy, rounded friendliness of current Korean consumer
apps: large type, white cards on a cool grey page, mint as the colour of
"covered", and pastel tints taken from the mask you chose.

**Typography.** Wanted Sans Variable for Korean and Latin (OFL-1.1, no
Reserved Font Name).

| Role | Size/line | Weight |
| --- | --- | --- |
| Display | 24/32 | 700 |
| Title | 18/26 | 700 |
| Body | 15/22 | 400 |
| Label | 15/22 | 600 |
| Caption | 13/18 | 400 |

Letter spacing -0.01 em on Display and Title only.

**Colour tokens.**

| Token | Light | Dark |
| --- | --- | --- |
| `bg.window` | `#F3F5F7` | `#12161A` |
| `bg.surface` | `#FFFFFF` | `#1A2026` |
| `bg.sunken` / dark `bg.raised` | `#E9ECF0` | `#242C34` |
| `border.subtle` | `#E3E7EC` | `#2D3640` |
| `border.strong` | `#7D8A98` | `#74828F` |
| `text.primary` (also the "ink" fill) | `#18212B` | `#EEF2F5` |
| `text.secondary` | `#586574` | `#A3AFBA` |
| `text.tertiary` | `#808C99` | `#74808C` |
| `accent` (primary fill, links) | `#0C7A62` | `#3FD0A6` |
| `accent.on` | `#FFFFFF` | `#06231B` |
| `accent.bright` (non-text: selected borders, toggles) | `#0E9675` | `#3FD0A6` |
| `accent.subtle` | `#E3F6EF` | `#12332B` |
| `success` | same as `accent` | same as `accent` |
| `warning` / `warning.subtle` | `#A25A00` / `#FFF1D6` | `#F0B95B` / `#33280F` |
| `danger` | `#C2372F` | `#FF8F85` |
| Mask tints (light only): white, beige, pink, blue, sky, black | `#F4F5F7` `#F3E9DC` `#FBE4EA` `#E1EAFB` `#DDF1FB` `#E6E8EB` | use `bg.raised` |

Contrast, light: primary on surface 16.26, on window 14.88; secondary on
surface 5.95, on window 5.45, on sunken 5.02; tertiary 3.43 (non-essential
only); `border.strong` on surface 3.52, on window 3.22; accent on surface
5.28; white on accent 5.28; accent on its subtle 4.70; `accent.bright` on
window 3.41 (non-text); primary on `accent.subtle` 14.48; warning on surface
5.25, on its subtle 4.70; primary on `warning.subtle` 14.56; danger 5.41;
white on ink 16.26; primary on the mask tints 13.45 to 13.98; secondary on
the beige tint 4.96. Dark: primary on surface 14.59, on window 16.15;
secondary on surface 7.35, on raised 6.33; tertiary 4.07; `border.strong`
on surface 4.17, on raised 3.59; accent on surface 8.44; `accent.on` on
accent 8.53; accent on its subtle 7.03; primary on `accent.subtle` 12.16;
warning 9.23 (8.13 on subtle); danger 7.45.

**Radius.** 8 (chips), 12 (buttons, inputs), 16 (cards, banner), 20
(preview frame, notice card), 9999 (pills, swatches).

**Spacing.** 4, 8, 12, 16, 20, 24, 32, 40. Control height 40; first-run
call-to-action 48; card padding 20; gap between cards 12; section gap 24.

**Elevation.** Cards are white on the grey page with no border (the
difference is decorative; every control inside has its own 3:1 cue).
Floating surfaces: offset (0, 8), blur 24, `#18212B` at 10%. In dark mode
there is no shadow; surfaces step up in lightness and take a 1 px
`border.subtle`.

**Icons.** Phosphor (MIT), Regular weight at 20 px; the Fill weight marks
selected and active states.

**Components.**

- Button: height 40, padding 20, radius 12, Label style. Primary = `accent`
  with white. Secondary = `bg.sunken` fill with `text.primary`, no border.
  Tertiary = text. First run uses one full-width 48 px primary button at
  the bottom of the step.
- Segmented control: pill track (radius 9999, height 40, `bg.sunken`);
  selected segment = ink fill (`#18212B`) with white text, 16.26:1, so the
  state is unmistakable.
- Radio card: radius 16, padding 16, `bg.surface`, an empty circle icon in
  `border.strong`. Selected: `accent.subtle` fill, 2 px `accent.bright`
  border, filled check-circle icon in `accent`.
- Swatch: 36 px circle in a 44 px cell, 1 px `border.strong` outline.
  Selected: 3 px ink ring with a 3 px gap, a check inside, and the name
  under it in Caption 600.
- State banner: a card (radius 16, padding 16) with the glyph in a 36 px
  circle. When covered, the card takes the tint of the current mask colour;
  attention states use `warning.subtle`.
- Notice card: 360 wide, radius 20, padding 20, one sentence in Label, an
  explanation in Caption, two pill buttons (secondary and tertiary). Neutral
  white; no tint.
- Tray glyph: rounder, 2 px stroke, filled bodies.

**Motion.** 200 ms ease-out as the standard; the check icon scales from
0.9 to 1.0 on selection; first-run steps cross-fade with a 12 px slide over
240 ms. No overshoot on status changes.

**Signature detail.** Two things. The pleat stepper: a mask's three
horizontal pleats double as the three required first-run steps and fill in
as each is completed. And the mask tint: the banner and selected surfaces
quietly take the pastel of the mask the user is wearing.

### Direction 3: 또렷 (Ttoryeot), "Crisp Mono"

**Concept.** Black ink on white paper with 1 px rules. Selecting something
"covers" it with solid ink, and the only colour in the interface is the
colour of your mask.

**Typography.** Geist Sans for Latin and digits, Pretendard as the Hangul
fallback in the same family stack, and Geist Mono for literal strings
("Garim Camera", versions, shortcuts). All OFL-1.1.

| Role | Size/line | Weight | Face |
| --- | --- | --- | --- |
| Display | 22/28 | 600 | Geist / Pretendard, -0.01 em |
| Title | 16/22 | 600 | Geist / Pretendard |
| Body | 14/20 | 400 | Geist / Pretendard |
| Label | 13/18 | 500 | Geist / Pretendard |
| Micro (Latin section labels, literals) | 11/14 | 500 | Geist Mono, +0.04 em, uppercase for Latin only |
| Micro (Korean) | 12/16 | 600 | Pretendard |

**Colour tokens.**

| Token | Light | Dark |
| --- | --- | --- |
| `bg.window` = `bg.surface` | `#FFFFFF` | `#0E0E0E` |
| `bg.sunken` / dark `bg.raised` | `#F2F2F2` | `#1A1A1A` |
| `border.subtle` (rules) | `#D9D9D9` | `#2E2E2E` |
| `border.control` | `#767676` | `#8A8A8A` |
| `text.primary` = `ink` | `#0A0A0A` | `#FAFAFA` |
| `text.secondary` | `#555555` | `#B0B0B0` |
| `text.tertiary` | `#767676` | `#8A8A8A` |
| `ink.on` | `#FFFFFF` | `#0E0E0E` |
| `success` | `#1B7A3D` | `#5FD08A` |
| `warning` | `#8F5200` | `#F0B040` |
| `danger` | `#C4281C` | `#FF7B6E` |
| Signal (the one accent; follows the mask): white, beige, pink, blue, sky, black | ink outline, `#AD8750`, `#E0668A`, `#2F66D8`, `#2C97CF`, `#0A0A0A` | `#FAFAFA`, `#D9BC94`, `#F29DB5`, `#6E9BF2`, `#7CC8EE`, outline `#8A8A8A` |

Contrast, light: primary 19.80; secondary 7.46 (6.66 on sunken); tertiary
and `border.control` 4.54; `ink.on` on ink 19.80; success 5.39; warning
6.22; danger 5.73; signals (non-text) beige 3.30, pink 3.26, blue 5.23, sky
3.26. Dark: primary 18.50 (16.67 on raised); secondary 8.90 (8.03 on
raised); tertiary and `border.control` 5.59 (5.04 on raised); `ink.on` on
ink 18.50; success 10.00; warning 10.10; danger 7.64; signals beige 10.64,
pink 9.44, blue 7.02, sky 10.44.

**Radius.** 2 (check boxes), 4 (buttons, inputs, segments, swatches), 6
(cards), 8 (notice card).

**Spacing.** 4, 8, 12, 16, 24, 32, 48 on a strict 8 px rhythm. Control
height 32. Sections are separated by 1 px rules and 24 px of space, not by
cards.

**Elevation.** None. The notice card and popover use a 1 px
`border.control` outline and a minimal shadow (offset (0, 2), blur 8, black
16%) only so they separate from whatever desktop is behind them. No hard
offset shadows.

**Icons.** Tabler Icons (MIT), outline, 1.5 px stroke variant, 16 px.

**Components.**

- Button: height 32, padding 12, radius 4, Label style. Primary = ink fill
  with `ink.on`. Secondary = 1 px `border.control`, border turns ink on
  hover. Ghost = text with underline on hover.
- Segmented control: one outlined box (1 px ink, radius 4) divided by 1 px
  rules; the selected segment is solid ink with `ink.on` text.
- Radio card: 1 px `border.control`, radius 6. Selected: 2 px ink border
  and a filled ink radio; no tinted fill.
- Swatch: 24 px rounded square (radius 4) in a 32 px cell, 1 px
  `border.control`. Selected: 2 px ink outline with a 2 px gap; the colour
  name in Micro beside the row.
- State banner: a 40 px bar with a 1 px bottom rule: an 8x8 signal square
  in the current mask colour, the state glyph, the sentence in Title.
  Attention states add a 2 px `warning` top rule and a `warning` glyph; the
  background stays paper.
- Notice card: 320 wide, radius 8, paper, 1 px outline, a Micro label, the
  sentence in Body 600, one primary (ink) and one ghost action.
- Tray glyph: solid geometric fills, no interior stroke detail.

**Motion.** 80 to 100 ms linear fades. The one expressive motion is the
"cover wipe": a selection's ink fill wipes in from the leading edge over
120 ms.

**Signature detail.** Selection covers: chosen items are fully covered in
ink while the rest stay outlined, which is the product's verb made visible.
The mask colour is the single accent, shown as the small signal square, so
the interface is strictly monochrome until the user picks a colour.

---

## 7. Deliverable C: recommendation, reasons, risks

### Recommendation

**Build on Direction 1 (담백) as the system, take the pleat stepper from
Direction 2 for first run, and ship Direction 3's palette as the
high-contrast theme that ui-spec 5.6 already requires.**

Reasons:

1. **It fits the specification as written.** ui-spec asks for a neutral,
   quiet notice card (5.2), monochrome state glyphs readable at 16 px (4),
   a 720x480 minimum window that holds a banner, a preview, a Look panel
   and an apps list (5.4), layouts that tolerate 40% longer text (6), and
   "nothing in this product is an alarm" (6.1). Direction 1's 28 px controls
   and hairline structure leave the most room for the preview; Direction 2's
   40 px controls and 20 px card padding need about 70 px more height for
   the five Look-panel controls (arithmetic estimate, not a measured
   mock-up), which matters in a 480 px-high window.
2. **It plays to what egui renders well.** Flat fills, 1 px strokes, 6 to
   12 px radii and one shadow are crisp in egui on every backend. It needs
   no blur, translucency or layout animation, and no theme crate.
3. **It is neutral across three operating systems.** It does not imitate
   macOS, Windows 11 or GNOME, so it is not uncanny on the other two, and it
   sits acceptably next to an unstyled native tray menu.
4. **One font file.** Pretendard covers Korean and Latin with consistent
   metrics (6.7 MB variable, or about 4.7 MB for three static OTF weights).
   Direction 3 needs three families and baseline tuning between Geist and
   Pretendard.
5. **The tone is right for the audience.** Students and office workers get
   a calm tool rather than a security console (Direction 3's stark contrast
   and mono labels lean that way) or a mobile app stretched onto a desktop
   (Direction 2's risk). The row of six masks supplies the "a little
   stylish" part without ornament.
6. **Measured accessibility margin.** Every text pair in section 6 for
   Direction 1 is at or above 4.5:1 except `text.tertiary`, which is
   reserved for disabled and placeholder text; every control boundary is at
   or above 3:1 on each surface it sits on.

What to change in Direction 1 before adopting it: decide the accent by
looking at it next to the six swatches (steel blue `#2F628F` is the safe
choice; Direction 2's deep mint `#0C7A62` is the friendlier alternative and
passes the same checks at 5.28:1), and raise first-run headings to
Direction 2's Display size (24/32) since first run has the space and is
where friendliness matters most.

### Risks

**Font rendering on Windows (highest risk).**

- egui renders greyscale text with hinting (0.34+) and optional subpixel
  positioning (0.35+); there is no ClearType-style LCD antialiasing. At
  100% scaling on a 1080p laptop panel, 12 to 13 px Hangul will look
  softer than native Malgun Gothic.
- Mitigations: body text at 14 px, nothing essential below 12 px; test
  the Pretendard variable TTF against the static OTF and static TTF at
  100/125/150% and pick by screenshot; try the 0.35 hinting-target option
  and consider Regular 400 versus a lighter instance because hinting
  thickens horizontal strokes; pin the egui version and add `egui_kittest`
  snapshot tests of a Korean and an English screen so a renderer change is
  caught.
- Fallback if the result is not acceptable: use larger sizes (Direction 2's
  15/22 body) before considering a different font.
- Licence detail: Pretendard has a Reserved Font Name. Shipping the
  unmodified file is fine; a subset or re-instanced file must be renamed.

**egui limits.**

- The native tray menu cannot be themed; only Garim-drawn surfaces carry
  the design. Keep the menu text identical to the banner sentence so the
  two feel like one product.
- The notice card and popover are separate borderless, always-on-top,
  transparent windows. Rounded corners and the drop shadow depend on window
  transparency, which is unreliable on Linux without a compositor and has
  open reports on Windows. Design the card so it still looks correct with
  square corners and a 1 px outline.
- Swatches, radio cards, the segmented control and the banner are custom
  widgets. Each needs its own focus ring, arrow-key handling, AccessKit
  role, name and selected state; egui 0.37's kittest check for unnamed
  inputs helps enforce this.
- No backdrop blur or vibrancy; none of the directions uses it.
- Right-to-left layout and complex-script shaping were not verified in
  egui 0.37. ui-spec 6 says RTL must stay possible; that needs a spike
  before any RTL locale is promised.
- egui shipped four minor releases with breaking changes between March
  and October 2026 (0.34 to 0.37); third-party crates lag. Keep the UI on core
  egui APIs and treat every extra egui crate as a pinned, optional
  convenience.
- The experimental `StyleProvider` (0.37) is tempting for tokens but is
  feature-gated and new; use plain `Visuals` and a token module for now.

**Dark mode.**

- The black mask swatch (`#26282B`) is 1.13:1 against the dark surface and
  the pale swatches are 1.1 to 1.6:1 against white, so the outline rule is
  mandatory in both themes.
- Shadows do not read on dark; the floating card relies on its border and
  a lighter surface.
- The preview is the brightest element; surrounding surfaces must stay
  neutral so skin tones and mask colours are not distorted by a tinted
  frame. This is one more reason not to tint the chrome (Direction 2's
  mask tint is light-theme only).
- Amber warning text on dark amber tint must be rechecked whenever the
  palette moves (currently 7.36:1).
- The tray icon follows the menu bar or taskbar theme, not the app theme:
  template image on macOS; separate light and dark ICO variants on Windows;
  on Linux the panel colour is unknown, so ship a symbolic icon and test on
  GNOME (with the AppIndicator extension), KDE and a light panel.

**Smaller risks.** A steel-blue accent can read as "default"; the mask row
has to carry the personality, so its drawing quality matters more than any
token. Mint as an accent (if chosen) overlaps with "success" by design and
must never be used for an attention state. Long translations: every label
sits in a flexible row; no fixed-width buttons.

---

## 8. Deliverable D: assets to download later

Nothing was downloaded. Adding fonts or icons is a dependency-level
decision (ask first; list in `THIRD_PARTY.md`; run the licence check).

### For the recommended system

| Asset | Exact file | Source | Licence file to bundle |
| --- | --- | --- | --- |
| Pretendard 1.3.9 | `PretendardVariable.ttf` (6,739,336 bytes); or `Pretendard-Regular.otf`, `Pretendard-Medium.otf`, `Pretendard-SemiBold.otf` (about 1.57 MB each) if the static files render better on Windows | https://github.com/orioncactus/pretendard/releases/tag/v1.3.9 (npm `pretendard@1.3.9`, `dist/public/variable/` and `dist/public/static/`) | `LICENSE.txt` (OFL-1.1; 4,419 bytes in the npm package). Keep all four copyright lines (Pretendard, Source, Inter, M PLUS 1) |
| Lucide | Only the SVGs used (expected about 25: camera, camera-off, settings, check, chevron-down, chevron-right, x, info, triangle-alert, circle-help, refresh-cw, external-link, image, monitor, eye, eye-off, palette, wrench, power, bell, bell-off, languages, copy, trash-2, sun, moon; names to be confirmed against the current set), or `lucide.ttf` from `lucide-static` | https://github.com/lucide-icons/lucide (npm `lucide-static@1.84.0`) | `LICENSE` (ISC plus the MIT notice for Feather-derived icons) |
| High-contrast theme | No extra asset | | |
| Garim glyphs | Four state glyphs and the mask silhouette, drawn in-house as SVG and as egui paths; tray exports: macOS template PNG 18 pt at 1x/2x, Windows ICO with 16/20/24/32 px in light and dark, Linux symbolic SVG | in-repo | GPL-3.0-or-later (our own) |
| Token file | `design/tokens.json` in DTCG 2025.10 shape, hand-written | https://www.w3.org/community/reports/design-tokens/CG-FINAL-format-20251028/ | none |

### Only if another direction is chosen

| Direction | Asset | Exact file | Licence file |
| --- | --- | --- | --- |
| 2 | Wanted Sans 1.0.3 | `WantedSansVariable.ttf` (4,669,352 bytes) from https://github.com/wanteddev/wanted-sans (npm `wanted-sans@1.0.3`, `fonts/variable/`) | `OFL.txt` (4,394 bytes) |
| 2 | Phosphor 2.1.2 | `Phosphor.ttf` (488,636) and `Phosphor-Fill.ttf` (449,252) from npm `@phosphor-icons/web@2.1.2`, or the `egui-phosphor` crate | `LICENSE` (MIT) |
| 3 | Geist 1.9.2 | `Geist-Variable.ttf` (169,056) and `GeistMono-Variable.ttf` (171,200) from npm `geist@1.9.2`, `dist/fonts/` | `LICENSE.txt` (OFL-1.1; check for a Reserved Font Name) |
| 3 | Pretendard 1.3.9 | as above (Hangul fallback) | as above |
| 3 | Tabler Icons 3.53.0 | individual SVGs, or a subset of `tabler-icons-300.ttf` (1,985,104 bytes unsubsetted) | `LICENSE` (MIT) |

### Optional, any direction

- Colour emoji for the 이모지 cover-mode picker: prefer the system emoji font
  through egui 0.37's font provider; bundling Noto Color Emoji (OFL-1.1 [R])
  adds roughly 10 MB [R].
- Japanese and Chinese device or app names: system fallback through the same
  provider; Pretendard JP is an alternative (size not verified).

### Do not download

Remix Icon 4.9+ (custom licence), SF Pro / SF Symbols, Segoe UI / Segoe
Fluent Icons, Toss Product Sans, the TDS Figma kit, any model-generated
"brand" imagery of real products.

---

## 9. Not verified (follow-up list)

- Product UI observations for Things 3, CleanShot X, Camo, Loom, Screen
  Studio, Shottr, Ice, Rectangle, Stats, Krisp, Arc/Dia, Notion, Stripe:
  general knowledge, no screenshots inspected today.
- Token values for Toss TDS, LINE LDS, Wanted Montage, Kakao, Naver, Fluent
  2 token packages, Geist hex values, Material 3 Expressive main spec.
- Licences recalled, not re-read today: Primer, Open Color, Tailwind,
  Heroicons, Iconoir, Noto Sans KR, Spoqa Han Sans Neo, Style Dictionary,
  Material Color Utilities, `re_ui`, SEED repository, Geist Reserved Font
  Name, SUIT Reserved Font Name. FSF's OFL and Apache-2.0 compatibility
  statements (gnu.org returned 503).
- Pretendard Hangul syllable count and whether its TTFs are hinted; file
  sizes of SUIT, Inter, IBM Plex Sans KR, Noto Sans KR.
- egui: exact variable-font registration API, hinting mode details (issue
  #8079), LCD antialiasing status (#2354), reduced-motion detection, RTL and
  BiDi support, `egui-phosphor` compatibility with 0.37, existence of
  `egui_cosmic`.
- APCA threshold tables beyond the Radix Lc 60 / Lc 90 statement.

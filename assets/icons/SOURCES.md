# Sources of the window's icons

Eight files from Lucide, https://github.com/lucide-icons/lucide, at tag
`1.91.0` (commit `bc3f40176b3c9a1a1a926652a1c4de414d8d6356`), folder
`icons/`, copied byte for byte. Each was fetched from

    https://raw.githubusercontent.com/lucide-icons/lucide/1.91.0/icons/<file>

`LICENSE` is Lucide's own `LICENSE` at that tag, whole and unmodified,
fetched from

    https://raw.githubusercontent.com/lucide-icons/lucide/1.91.0/LICENSE

It holds the ISC License of Lucide Icons and Contributors and, "for the
icons listed above", the MIT License of the Feather project (Copyright
2013-present Cole Bemis). The icons it lists as derived from Feather
include `x`, `arrow-left`, `chevron-right`, `chevron-down` and
`external-link`; `circle-question-mark` is listed in the LICENSE as
`help-circle`; it does not list `settings` or `globe`. Upstream has no
`NOTICE` file.

Nothing is rendered from these files ahead of time: Garim embeds their text
and draws them as strokes when the window is painted
(`crates/garim-app/src/window/icons.rs`).

| File | What it draws in Garim | Terms | SHA-256 |
| --- | --- | --- | --- |
| `settings.svg` | the Settings button's gear | ISC | `0ae27fd0f81999229e3127ac96c5b32edfea448e291d509e76212b917551d66b` |
| `circle-question-mark.svg` | the Help button's mark | ISC; MIT (Feather, Cole Bemis), listed in the LICENSE as `help-circle` | `f7a980368d74bc78cbdae2a53819df8dcc05bfbbd6a7f015765855bcb132fffc` |
| `external-link.svg` | the mark after an address in About | ISC; MIT (Feather, Cole Bemis) | `3891241b8c3bfc3a8a930078f26ffc5a7e9763da6d0162ace2050b28d4c1d1fe` |
| `arrow-left.svg` | the back button | ISC; MIT (Feather, Cole Bemis) | `c5f4b88076108eb1a0d95336e1aa7e7bb1419a3a92af96f6247d88cd3456f933` |
| `x.svg` | the close marks: the bar's, where it has one, and the preview strip's | ISC; MIT (Feather, Cole Bemis) | `4a9cdab38fbb96162e7dace28e33f4ca0e49d8963a6162abc3d4691b7d675117` |
| `chevron-right.svg` | the chevron at the end of a row or link that opens another screen | ISC; MIT (Feather, Cole Bemis) | `2758143d7b2434e4aa7307dfd34405c87909ff4052f21b5f3f40d45224b4f19b` |
| `chevron-down.svg` | the chevron at the right of a select (a drop-down list) | ISC; MIT (Feather, Cole Bemis) | `66ea878e72ed3488bb3b464c39dfdccee8d1f78e560dccea40e5e12da0e87e87` |
| `globe.svg` | the mark beside the title of the language setting | ISC | `82c6b8fa0b8e8d775ec9becd86f74a4e50bff7bee4c81f7362de45348504f14d` |
| `LICENSE` | Lucide's licence, whole | | `b495047bd93a9b06913511076f504daba17d5bbeb3e0650f3bb53a4220329c57` |

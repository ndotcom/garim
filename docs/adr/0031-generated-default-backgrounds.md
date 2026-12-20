---
status: "accepted"
date: 2026-12-20
decision-makers: maintainer
relates-to: ADR-0001 (licence), ADR-0028 (the background effect), `.claude/rules/licensing.md` ("Generated images")
---

# The default backgrounds are 24 generated pictures, bundled under the rule for generated images

> **Accepted on 2026-12-20, on the maintainer's statement in the pull
> request that adds the pictures and on `license-auditor`'s review.**

## Context and Problem Statement

Garim offers default pictures when 배경 is set to 이미지: three CC0
photographs and six scenes drawn for Garim (two more photographs lie in
the tree, held out for legible text). The maintainer asked for more and
more varied pictures, was shown 24 generated ones in twelve styles, and
decided (2026-12-20): "전부 좋다. 기존 배경이미지는 다 날리고 이것들로
하면 좋겠어". Two of them (furniture resembling known products; a mark
in a corner) were then regenerated; the maintainer was shown the
replacements and chose ("응 그렇게 해").

`licensing.md` already has a rule for generated images (maintainer,
2026-12-08) and one asset under it, the application icon
(`assets/icon/SOURCES.md`). This is the first time a whole set is
generated, by an agent on the maintainer's request and with no change
by a person afterwards. No person made these pictures in the sense of the
rule's last clause: an agent wrote the prompts and ran the tool at the
maintainer's request, on the maintainer's account. This ADR reads that
clause as asking the maintainer, who requested, accepted and
contributes them, to state their origin as the agents reported it; the
maintainer approved that reading on 2026-12-20 ("응") by amending the
rule's sentence to
"… and the person who made the image, or, for an image an agent
generated at a person's request, that person, states its origin
themselves in the pull request, saying that an agent made it and what
they did not see themselves". Under which licence statement are the 24
bundled, what is recorded, and in what form are they shipped?

## Decision Drivers

- Licence hygiene (invariant 5) and the generated-images rule as
  written: the tool's terms quoted in `SOURCES.md`, the origin
  disclosed, "to the extent that the file is subject to copyright",
  never described as made by hand, `license-auditor` before the commit,
  the origin stated in the pull request.
- One form for generated assets in this repository.
- A background is calm behind a person: no face, no legible text,
  nothing recognisable as a product, place or artwork.
- Size of the application.

## Considered Options

1. The icon's form: contributed by the maintainer under
   GPL-3.0-or-later, to the extent that the files are subject to
   copyright; origin and terms in `SOURCES.md`.
2. A CC0-1.0 dedication to the extent any rights exist.
3. Do not bundle generated pictures.

## Decision Outcome

Chosen option: 1, because the rule and its first asset already use it,
and a second form for the same kind of asset would need its own reason.
The nine compiled defaults and the two held-out photographs are
removed, the six SVG sources included (they stay in history).

License consequence: none to `deny.toml` or `cargo about`;
`THIRD_PARTY.md`'s row for the photographs is replaced by one for these
pictures ("GPL-3.0-or-later, to the extent subject to copyright;
contributed by the maintainer; generated with OpenAI image
generation"), because `THIRD_PARTY.md` ships with every release and
`SOURCES.md` does not; the icon has no such row (a gap for a later
change). The
release gate on the photographs' licence (`docs/release.md`, "Before a
tag") goes with the photographs; this set needs none, its terms and
wording being reviewed before it is committed. No licence file is added
under `assets/backgrounds/`: the licence is the project's `LICENSE`;
`SOURCES.md` is a record and is not packaged, as the icon's is not.

- **`assets/backgrounds/SOURCES.md`** says: generated on 2026-12-20
  with OpenAI's image generation through Codex's built-in image tool
  (codex-cli 0.160.0, as the sessions record), signed in with the
  maintainer's personal ChatGPT Pro plan (maintainer, 2026-12-20), so
  OpenAI's Terms of Use apply; the originals' C2PA manifests name the
  software agent "ChatGPT", version "gpt-image", digital source type
  "trainedAlgorithmicMedia"; no person changed the pictures: they were
  scaled, cropped by one pixel row and encoded; the prompts were written by an AI coding
  agent on the maintainer's request and passed to the image tool by
  Codex, which may have reworded them: each is given as Codex reported
  passing it (the tool calls' arguments were not recorded); no person
  wrote or edited a prompt;
  the sentence of the terms relied on, quoted with its URL and
  effective date, as the icon's record does; the licence sentence in
  the icon's words; SHA-256 of each bundled file and of its original;
  the visual check (no person or face, no legible text or logo, no
  recognisable product, landmark or known artwork; two pictures were
  regenerated for it).
- **Wording**: no file stem, name in the UI, accessible name or licence
  line calls a picture a photograph (사진) or drawn. The licence screen
  says they are generated.
- **Form**: 1280×720 baseline JPEG, quality 88, 4:2:0, no metadata
  (re-encoding breaks the C2PA manifests' hash binding, so they are not
  copied; `SOURCES.md` and `THIRD_PARTY.md` carry the disclosure; the
  files may keep an invisible watermark). Total 1,893,001 bytes (1.81 MiB; as PNG about 20 MiB);
  the compiled set grows by 0.56 MiB. The originals are kept by the
  maintainer outside the repository.
- **Names and order**: no new stem reuses a removed one, so a settings
  file naming a removed picture reads the first default by the existing
  path, with no mapping. The order and the first default (the warm
  living room) are in the UI specification.
- There is deliberately no build without these pictures.

### Consequences

- Good: more varied defaults under a form the repository already has.
- Bad: Garim's own drawn scenes leave the tree. The licence covers only
  what is subject to copyright, which may be nothing. OpenAI's terms
  say output may not be unique; neither the terms nor the licence
  cover a picture that resembles someone else's work or design, hence
  the visual check. Projects that refuse generated artwork may not
  take these files.
- The picker must show 24: a scrolling grid, built first.
- Not legal advice.

### Confirmation

`license-auditor` reviews the terms with this ADR, and the wording
(`SOURCES.md`, the names, the licence screen) on the working tree
before the pictures are committed; the maintainer states in the pull request that adds
them, as the amended rule asks, that an agent made them and what they
did not see themselves, their contribution, and that Codex was logged
in with their personal ChatGPT plan (if it was an API key, OpenAI's
Services Agreement applies instead; its clause on output is the
same); this ADR is marked accepted in that pull request. In the
change: tests that every compiled default has a `SOURCES.md` row with
its SHA-256 and every row is a compiled default, and that no stem or
name says photo or drawn; every sentence that describes the present
defaults changed, among them `CLAUDE.md`'s layout line for
`assets/backgrounds/` and `assets/backgrounds/README.md`; records of
earlier decisions (ADRs, the roadmap's past entries, research notes)
are kept as written.

## Pros and Cons of the Options

### 1. The icon's form

- Good: the rule's wording exists to avoid claiming more than can be
  shown; one form in the tree. OpenAI Terms of Use (effective
  2026-01-01): "We hereby assign to you all our right, title, and
  interest, if any, in and to Output."; no condition on redistribution;
  output must not be represented as human-generated.
- Bad: where no copyright exists, a copyleft licence binds nobody
  (Gentoo's council names that doubt, 2024-04-14). No outside project
  was found that licenses generated images under a copyleft licence;
  the licence research recommended option 2, and this ADR departs from
  it for one form in the tree. Unlike the icon, which a person had
  cleaned and enlarged, these pictures carry no human change at all.

### 2. CC0-1.0

- Good: what projects that publish generated media write: public
  domain or CC0 (Wikimedia Commons tags them {{PD-algorithm}} and
  recommends an added free licence for the UK and China; the REUSE FAQ offers, for files that
  may not be copyrightable, either the project's own licence or CC0).
- Bad: a second form beside the icon's; a dedication is made by the
  rights holder in their own words.

### 3. Do not bundle

- Gentoo refuses generated contributions; NetBSD presumes generated
  code tainted (images not addressed); KDE's and Ubuntu's wallpaper
  contests refuse generated entries; Debian's 2026 resolution and the
  ASF allow them on the contributor's responsibility. They disagree;
  the maintainer chose to bundle.

## More Information

Precedents with links and quotations:
`research_notes/generated-backgrounds-licence-2026-12-20.md`. U.S.
Copyright Office (88 Fed. Reg. 16190, 2023; "Copyrightability",
January 2025): prompts alone do not make the user an author. Thaler v.
Perlmutter (D.C. Cir. 2025-03-18; certiorari denied 2026-03-02):
copyright requires a human author; the court did not decide whether a
person who prompts or runs the machine is one. The
Korea Copyright Commission's guide on generative AI (December 2023)
says the same of output without human creative contribution. All 24
pictures were run through Garim's pipeline as still clips; one (the
pixel-style room, `pixel-room`) draws a detection. A background is composed after detection, so
nothing follows from it. Wording to be reviewed by the maintainer.

# Bundling AI-generated background pictures: licence research (2026-12-20)

Question: may 24 default virtual-background pictures generated with OpenAI's
image generation (via the Codex CLI's built-in image tool, December 2026, from
prompts written by an agent) be bundled in a GPL-3.0-or-later app, under what
stated licence or dedication, and how are they recorded?

Short answer: yes, they can be bundled. The precedent-backed way is to record
them as machine-generated, claim no copyright, dedicate whatever rights may
exist under CC0-1.0, and keep a provenance record (tool, model if known, date,
prompt, SHA-256, a note of the visual check) in the SOURCES file. Claiming
them under GPL-3.0-or-later is the weakest of the options, because in the US
and Korea such pictures most likely have no copyright for the project to
license, and a licence statement that asserts ownership which does not exist
is the thing Gentoo cites against AI content ("weaken ... claims to copyright
and void the guarantees given by copyleft"). Not bundling is what several
desktops do for their own wallpapers, but their reason is a rule of their
contests (authorship, CC-BY-SA), not a legal bar.

Legend: [READ] = I opened the primary page or PDF and the quotation is from
it; [SECONDARY] = from a search summary or press report, not verified at the
source; [NOT OPENED] = tried and failed.

## 1. OpenAI's terms on output

**Terms of Use (individuals)** [READ] https://openai.com/policies/row-terms-of-use/
— "Effective: January 1, 2026" (previous version 2024-12-11). Covers
"ChatGPT, DALL·E, and OpenAI's other services for individuals".

- Ownership: "you (a) retain your ownership rights in Input and (b) own the Output."
- Assignment: "We hereby assign to you all our right, title, and interest, if any, in and to Output."
- Similarity: "output may not be unique and other users may receive similar output from our Services." The assignment "does not extend to other users' output or any Third Party Output."
- Restrictions relevant here: you may not "Represent that Output was human-generated when it was not." (Also: not "Use Output to develop models that compete with OpenAI".)
- No attribution or labelling requirement found.

**Services Agreement (business/API)** [READ] https://openai.com/policies/services-agreement/
— "Effective: January 1, 2026". Applies "only ... to use of OpenAI's APIs,
ChatGPT Enterprise, ChatGPT Business, ..." §4.1: Customer "owns all Output";
"OpenAI hereby assigns to Customer all OpenAI's right, title, and interest, if
any, in and to Output." §4.4: "Output may not be unique, and other users may
receive similar content from OpenAI's services." No attribution requirement.

**Service Terms** [READ, effective date not captured]
https://openai.com/policies/service-terms/ — §4: output of code generation
features, including Codex, "may be subject to third party licenses, including,
without limitation, open source licenses." Nothing on image output, C2PA or
labelling of images. The only "do not strip AI indicators" rule is in §1(b)
(Prompt-to-Voice, speech), not images.

**Usage Policies** [READ] https://openai.com/policies/usage-policies/ —
"Effective: December 17, 2026". Nothing on labelling or distributing generated
images; prohibits "attempts to infringe on intellectual property rights of others".

**Codex specifically**: no Codex-specific ownership term found. The Codex for
OSS program terms (https://learn.chatgpt.com/docs/codex-for-oss-terms) [READ]
only say they supplement the "OpenAI Terms of Use, Privacy Policy, applicable
service terms" and "OpenAI policies that govern your use of ChatGPT, Codex,
the API"; nothing on output. Which of the two contracts governs depends on how
Codex was signed in (a personal ChatGPT plan → Terms of Use; a Business/
Enterprise plan or an API key → Services Agreement). Both say the same on
ownership, assignment, non-uniqueness and absence of attribution duty, so the
answer does not change. The ASF's tracker lists "Codex CLI" under "You own the
output" [SECONDARY, https://apache.org/legal/generative-tooling-terms-reviewed.html].

**Provenance metadata** [READ] https://help.openai.com/en/articles/8912793 —
"Images generated with ChatGPT or the OpenAI API include both signals" (C2PA
Content Credentials and SynthID). "platforms, editing tools, and file
conversions may remove it." The page does not mention Codex (a search summary
said it did; the page I read does not). No term obliges a user to keep the
metadata for images. Consequence: if the files are re-encoded (e.g. resized to
1280×720 PNG), C2PA is probably lost; the SOURCES file is then the record.

Reading: nothing in OpenAI's terms forbids redistributing generated images or
licensing them to others; the one live restriction is not to present them as
human-made. A SOURCES entry that says "generated with OpenAI image generation"
satisfies that.

## 2. Copyright status of purely AI-generated images

**US Copyright Office, registration guidance, 88 Fed. Reg. 16190, 16 March 2023** [READ]
https://www.govinfo.gov/content/pkg/FR-2023-03-16/html/2023-05321.htm
- "copyright can protect only material that is the product of human creativity"
- "when an AI technology receives solely a prompt from a human and produces complex written, visual, or musical works" (the fetch tool returned only this opening; the sentence goes on to say the traditional elements of authorship are determined and executed by the technology, not the user, which I know from memory and did not see in this session's read).
- "these prompts function more like instructions to a commissioned artist"
- "applicants have a duty to disclose the inclusion of AI-generated content"; content "more than de minimis should be explicitly excluded".

**US Copyright Office, Copyright and AI Part 2: Copyrightability, January 2025** [READ, PDF]
https://www.copyright.gov/ai/Copyright-and-Artificial-Intelligence-Part-2-Copyrightability-Report.pdf
- "Copyright does not extend to purely AI-generated material, or material where there is insufficient human control over the expressive elements."
- "The Office concludes that, given current generally available technology, prompts alone do not provide sufficient human control to make users of an AI system the authors of the output. Prompts essentially function as instructions that convey unprotectible ideas."
- Conclusion: "Prompts alone, however, at this stage are unlikely to satisfy those requirements."
- Human selection/arrangement or modification can be protected (the report's analysis of expressive inputs and modification); this matters only if a human edited the pictures.

**Thaler v. Perlmutter, No. 23-5233 (D.C. Cir., decided March 18, 2025)** [READ, PDF]
https://media.cadc.uscourts.gov/opinions/docs/2025/03/23-5233.pdf
- "the Copyright Act of 1976 requires all eligible work to be authored in the first instance by a human being."
- "the human authorship requirement does not prohibit copyrighting work that was made by or with the assistance of artificial intelligence. The rule requires only that the author of that work be a human being".
- The court did not reach Thaler's argument that he was the author through making and using the machine ("Nor do we reach ...").
- Certiorari denied: Supreme Court docket 25-449, March 2, 2026, "Petition DENIED." [READ] https://www.supremecourt.gov/docket/docketfiles/html/public/25-449.html

**South Korea: Korea Copyright Commission / MCST, 생성형 AI 저작권 안내서 (저작권관계자료 2023-10, December 2023, posted 2024-01-16)** [READ, PDF]
Page: https://www.copyright.or.kr/information-materials/publication/research-report/view.do?brdctsno=52591
(Korean PDF sha256 a0c786f0992d3e227fef6471763d29fc14de622635568a5e7a46ea7bb02bc319)
- "AI 산출물 자체는 저작물로 보호되지 않으므로, AI 산출물에 인간이 창작성을 부가함으로써 저작물성이 인정되는 경우에만 저작자 내지 저작권 귀속에 대한 논의 가능"
- "어떠한 표현 행위에도 인간의 창작적 기여가 있었다고 볼 수 없는 AI 산출물에 대한 저작권 등록 불가"
- "AI 산출물이 기존의 저작물과 같거나 유사하다고 판단되는 경우에는 저작권 침해 문제가 제기될 수 있음" (judged by 의거성 and 실질적 유사성).
- The guide says it is not a binding interpretation; courts decide. A June 2025 follow-up registration guide (생성형 인공지능 활용 저작물의 저작권 등록 안내서) keeps "human creative contribution" as the test [SECONDARY, not opened].

**EU** — no statute on AI output. The CJEU's originality standard requires a
human: Painer, C-145/10 [READ, EUR-Lex CELEX 62010CJ0145]: protected if it "is
an intellectual creation of the author reflecting his personality and
expressing his free and creative choices". From this, a prompt-only picture is
most likely unprotected in the EU too, but no CJEU ruling on AI output exists
(I found none). The AI Act (Reg. 2024/1689) [READ, EUR-Lex]: Art. 50(2)
puts machine-readable marking on *providers* (OpenAI); Art. 50(4) requires a
*deployer* to disclose a "deep fake", defined (Art. 3(60)) as content that
"resembles existing persons, objects, places, entities or events and would
falsely appear to a person to be authentic or truthful". Applies from 2 August
2026 (Art. 113). Generic invented rooms and landscapes are not deep fakes; a
photoreal picture of a real, recognisable place could be argued to be one.
(Whether a 2025-2026 "digital omnibus" amended Art. 50 dates: not checked.)

**UK (counter-case)** [READ] CDPA 1988 s. 9(3),
https://www.legislation.gov.uk/ukpga/1988/48/section/9: "In the case of a
literary, dramatic, musical or artistic work which is computer-generated, the
author shall be taken to be the person by whom the arrangements necessary for
the creation of the work are undertaken." So in the UK (and per Commons, also
some protection in China) rights may exist, and they would sit with whoever
made the arrangements, i.e. the maintainer. This is why a dedication that
works "to the extent any rights exist" is the safer statement than "public
domain" alone.

**What follows for a licence statement.** A licence grants permission under
rights the licensor holds; where no copyright exists, a licence grants
nothing, but it also does no harm unless it asserts ownership. CC0 is built
for exactly this uncertainty [READ, https://creativecommons.org/publicdomain/zero/1.0/legalcode.txt]:
the Affirmer applies it "to the extent that he or she is an owner of Copyright
and Related Rights in the Work", and §3 "Public License Fallback" grants a
permissive licence where the waiver fails. §4(a) "No trademark or patent
rights ... are waived" and §4(c) "Affirmer disclaims responsibility for
clearing rights of other persons" — so CC0 does not cure a resemblance to
someone else's work (section 4 below). REUSE's FAQ [READ,
https://reuse.software/faq/] has no AI entry; for "uncopyrightable files" it
says "Some files, such as those generated by code ... may not be
copyrightable" and gives two options: your regular licence, or waive with
"CC0-1.0 or a similar public domain dedication". Wikimedia Commons (official
guideline) tags such files public domain *and* recommends an additional free
licence tag for jurisdictions like the UK (below).

## 3. Free-software precedents

1. **Gentoo** — Council vote 2024-04-14 [READ] https://wiki.gentoo.org/wiki/Project:Council/AI_policy:
   "It is expressly forbidden to contribute to Gentoo any content that has been
   created with the assistance of Natural Language Processing artificial
   intelligence tools." Reason 1: "the regulations concerning copyright of
   generated contents are still emerging worldwide", and such content could
   "weaken Gentoo claims to copyright and void the guarantees given by copyleft
   licensing." (Scope: Gentoo's own contributions, not upstream software.)
2. **NetBSD** — commit guidelines [READ] https://www.netbsd.org/developers/commit-guidelines.html:
   "Code generated by a large language model or similar technology, such as
   GitHub/Microsoft's Copilot, OpenAI's ChatGPT, or Facebook/Meta's Code Llama,
   is presumed to be tainted code, and must not be committed without prior
   written approval by core." (About code; images not addressed.)
3. **Debian** — GR 2026/vote_002 "LLM usage in Debian", voting 2026-08-15 to
   2026-08-28 [READ] https://www.debian.org/vote/2026/vote_002.en.html:
   winner "Option 5 'Responsible Use of Generative AI'" (beat "None of the
   above" 281:126; ban options failed). Text: "the legal status of material
   produced by generative AI systems remains the subject of ongoing
   discussion"; the Project "does not seek to resolve these unsettled legal
   questions through this General Resolution"; contributors are expected "to
   consider the provenance and licensing implications of material they
   contribute"; "The responsibility for every contribution rests with the
   contributor who submits it"; disclosure encouraged "but do not require
   them to do so". Covers "other media published within the Debian Project";
   no image-specific rule.
4. **Fedora** — AI-Assisted Contributions Policy, approved by the Council
   22 Oct 2025 [NOT OPENED: docs.fedoraproject.org and forge.fedoraproject.org
   returned a bot-protection page; SECONDARY via LWN/The Register/search]:
   AI use allowed, contributor accountable, disclosure recommended via an
   `Assisted-by:` trailer, and for non-code contributions via "document
   preambles, design file metadata". Large-scale initiatives excluded.
5. **Apache Software Foundation** — Generative Tooling guidance (dated August
   2026) [READ] https://apache.org/legal/generative-tooling.html: generated
   content may be contributed if the tool's terms "do not place any
   restrictions on use of the output" contrary to the OSD, and at least one
   of: output not copyrightable; no third-party material; third-party material
   "used with permission". Recommends "Generated-by: <Name of Tool> <Version>".
   On images: "As with documentation, the above principles would still apply",
   while noting the details "quickly become complex".
6. **KDE** — Plasma 6 wallpaper competition, 14 Aug 2023 [READ]
   https://discuss.kde.org/t/wallpaper-competition-announcement/3773 : "The
   wallpaper must be original, created specifically for this contest, and
   released under the CC-BY-SA-4.0 license." "Therefore no submissions using AI
   art will be accepted." KDE's wallpaper design guidelines allow AI concept
   art for inspiration only [SECONDARY].
7. **Ubuntu** — Resolute Raccoon 26.04 wallpaper competition, 4 Dec 2025 [READ]
   https://discourse.ubuntu.com/t/resolute-raccoon-26-04-wallpaper-competition/73131 :
   "We do not currently allow AI generated works to be considered for our
   wallpaper competitions." Entries licensed CC BY-SA 4.0 or CC BY 4.0. Ubuntu
   Studio 24.04's contest gave the reason: AI tool licences not matching the
   contest licence and the unsettled ownership of AI artwork [SECONDARY].
8. **GNOME** — no rule on AI wallpapers found (searched gnome-backgrounds
   issues, GNOME wiki Attic submission policy, HIG backgrounds page via search
   results). "No precedent found" for GNOME, with those searches.
9. **Wikimedia Commons** — guideline "Commons:AI-generated media" [READ]
   https://commons.wikimedia.org/wiki/Commons:AI-generated_media : "All
   AI-generated media should include the" {{PD-algorithm}} tag; uploaders
   should "document the prompt used to generate the media in the file
   description"; a free licence tag recommended in addition for UK/China.
   Template text [READ]: "This file is in the public domain because it is the
   work of a computer algorithm or artificial intelligence and does not
   contain sufficient human authorship to support a copyright claim."
10. **Repositories that ship AI images** (small, not authoritative; [READ]):
    - gteki PR #131 (merged 2026-10-22) https://github.com/nurockplayer/gteki/pull/131 :
      licence table "AI-generated 2D images ... | CC0-1.0"; per-file provenance
      JSON with `license_spdx: "CC0-1.0"`, `ai_generated: true`,
      `brands: "none (fictional only)"`; REUSE.toml maps every file.
    - e17o4/CCO-ai-asset https://github.com/e17o4/CCO-ai-asset : "These assets
      are released under CC0 1.0 Universal." "The base images in this
      collection were generated using OpenAI image-generation tools and curated
      and/or edited by the collection creator." "No third-party artwork was
      intentionally used as source material."
    I found no GPL desktop app of standing (GNOME/KDE app, OBS plugin) that
    ships AI-generated default images with a recorded licence; one generic
    extended web search, plus the GNOME/KDE searches above. Not exhaustive.
11. **SPDX 3.0 AI profile** [READ] https://spdx.github.io/spdx-spec/v3.0.1/model/AI/AI/ :
    documents "AI software packages (i.e. systems)" and models/datasets; it has
    nothing for marking a file as AI-generated. No REUSE/SPDX field for that
    exists; projects use a free-text comment or a side file.

Where they disagree: Gentoo and NetBSD refuse (or gate) AI content on legal
uncertainty; KDE and Ubuntu refuse AI art in wallpaper contests because the
contests demand original authorship under CC-BY-SA; Debian, Fedora and ASF
allow it with the contributor accountable, disclosure encouraged and
provenance/licence considered; Commons and the small repos that do ship AI
images all record them as public domain / CC0 with the generator named, none
under a copyleft licence. No precedent found that ships AI images under GPL.

## 4. Risks particular to pictures

- **Resemblance to an existing work**: OpenAI says output "may not be unique";
  the Korean guide says infringement follows the ordinary test (의거성 +
  실질적 유사성); Commons: if "clear similarities to specific copyrighted works
  are evident" the file is deleted, and depictions of proprietary characters
  "probably" infringe. CC0 §4(c) disclaims clearing others' rights, so the
  dedication does not cover this risk; only a check does.
- **Trademarks/brands**: none of the sources gives an image rule; gteki records
  `brands: "none (fictional only)"` per file; CC0 §4(a) leaves trademarks
  untouched. Practical check: no logos, product designs, legible text or real
  signage in a picture.
- **Real places and people**: AI Act Art. 50(4) deep-fake disclosure applies
  only to content resembling existing persons/places that would appear
  authentic; an invented room is outside it. No people in the pictures also
  avoids personality-rights questions (and suits a face-covering product).
- **What precedents do**: Commons — record prompt and tool; delete on evident
  similarity. Fedora — disclosure in "design file metadata". ASF —
  "Generated-by" token; third-party material only with permission. Debian —
  contributor considers provenance, stays responsible. gteki — per-file
  provenance with a brands field. I found no project policy that requires a
  reverse image search; it is cheap and is the only check that looks for a
  near-copy, so it is a reasonable addition but not a precedent-backed rule
  ("no precedent found": searches above did not surface one).

## 5. Options and recommendation

(a) **Record as generated; no copyright claimed; CC0-1.0 to the extent any
rights exist; provenance in SOURCES.** Supported by: Commons (PD-algorithm plus
a free licence tag for UK/China), REUSE FAQ (CC0-1.0 for uncopyrightable
files), gteki and the CC0 asset repo (CC0 + ai_generated), US Copyright Office
2023/2025 and Thaler (no copyright from prompts alone), the Korean guide (AI
output itself not a work), UK s. 9(3) (rights may exist → the CC0 waiver and
fallback cover them), OpenAI's terms (user owns and is assigned whatever
exists; no attribution; only "do not present as human-made"). CC0 is
compatible with redistribution inside a GPL-3.0-or-later program, and the
project already ships CC0 photographs, so it fits the existing SOURCES layout.

(b) **Claim them under GPL-3.0-or-later.** No precedent found doing this for
AI images. It asserts authorship the US and Korean authorities say does not
exist for prompt-only output; Gentoo's council names exactly this as a reason
to refuse AI content. It would also blur the project's existing line between
"own drawings (GPL)" and third-party/CC0 files.

(c) **Do not bundle.** Supported by Gentoo, NetBSD (code), KDE and Ubuntu
(wallpaper contests). Their reasons are project-specific (contest licence and
originality rules, project-wide AI bans); none is a legal prohibition, and
Debian, Fedora and ASF now accept AI-assisted material under accountability
and disclosure.

**Recommendation: (a).** Suggested statement for each file:
"Generated with OpenAI image generation (Codex CLI image tool, model <as
recorded>, <date>) from a prompt written for this project; no human authorship
is claimed. To the extent any copyright or related rights exist, they are
dedicated to the public domain under CC0-1.0." SPDX tag
`CC0-1.0`. SOURCES entry per file: file name, SHA-256 of the bundled file,
"AI-generated: yes", tool and model as recorded in the Codex session, date,
the full prompt, whether a human edited it (if so, what), and a line recording
the visual check (no logos, text, real brands, recognisable real place or
person; no evident resemblance to a known work) and, if done, the reverse
image search and its date. Keep the original generated file (with any C2PA
manifest) outside the repository as the provenance copy, and note in the
entry that the bundled PNG was re-encoded. Do not word anything as if the
pictures were drawn by the project.

Open points I could not settle: the exact model name the Codex image tool used
(must come from the session record); whether Codex images carry C2PA (the help
page names ChatGPT and the API only); Fedora's verbatim text (site blocked
automated reading); a Korean or EU court ruling specific to AI images (none
found).

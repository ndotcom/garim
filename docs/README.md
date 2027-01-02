# docs/

| Directory | Contents | Who writes it |
| --- | --- | --- |
| `adr/` | Architecture Decision Records (MADR 4 format, `NNNN-title.md`). One decision per file; superseded ADRs stay and point forward. Create with `/adr`. | humans + Claude (proposed), humans accept |
| `architecture.md` | Current crate map, frame pipeline state machine, IPC formats. Kept in sync when ADRs are accepted. | humans |
| `release.md` | Release checklist: tag, build matrix, signing, notarization, model license bundle, update manifest. | humans |
| `privacy.md` | User-facing privacy statement derived from `.claude/rules/privacy-invariants.md`. | humans |
| `how-covering-works.md` | User-facing: the cover styles, which faces are covered, the Mask style, what is sent when no face is found. Linked from the README. | humans + Claude |
| `known-limits.md` | User-facing: the known limits of the current release. Linked from the README. | humans + Claude |
| `updates.md` | User-facing: how Garim checks for, downloads and installs updates. Linked from the README. | humans + Claude |
| `windows.md` | User-facing: what to know when Garim runs on Windows. Linked from the README. | humans + Claude |
| `../reports/`, `../research_notes/` | The research that produced the initial decisions. Read-only history; cite from ADRs rather than copying. | research sessions |

Agent instructions live in `CLAUDE.md` and `.claude/`, not here.

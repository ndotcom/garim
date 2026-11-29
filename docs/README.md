# docs/

| Directory | Contents | Who writes it |
| --- | --- | --- |
| `adr/` | Architecture Decision Records (MADR 4 format, `NNNN-title.md`). One decision per file; superseded ADRs stay and point forward. Create with `/adr`. | humans + Claude (proposed), humans accept |
| `architecture.md` | Current crate map, frame pipeline state machine, IPC formats. Kept in sync when ADRs are accepted. | humans |
| `release.md` | Release checklist: tag, build matrix, signing, notarization, model license bundle, update manifest. | humans |
| `privacy.md` | User-facing privacy statement derived from `.claude/rules/privacy-invariants.md`. | humans |
| `../reports/`, `../research_notes/` | The research that produced the initial decisions. Read-only history; cite from ADRs rather than copying. | research sessions |

Agent instructions live in `CLAUDE.md` and `.claude/`, not here.

---
name: adr
description: Write or update an Architecture Decision Record in docs/adr/ using the MADR template. Use when a change adds a crate, model, dependency with a non-trivial license, IPC format, platform backend, or reverses an earlier decision.
argument-hint: [short decision title]
allowed-tools: Read, Glob, Grep, Write, Bash(git log *), Bash(ls *)
---

# Architecture Decision Record

Create `docs/adr/NNNN-<kebab-title>.md` where `NNNN` is one more than the
highest existing number. Current ADRs:

!`ls docs/adr/ 2>/dev/null | sed 's/^/- /'`

Decision requested: $ARGUMENTS

## Steps

1. Read `docs/adr/0000-template.md` and the two or three most related
   existing ADRs so the new one links to them (`Supersedes` / `Relates to`).
2. Read the relevant section of `reports/*.md` or `research_notes/` if the
   decision concerns models, drivers, licensing or distribution; cite the
   file and heading in "More Information" instead of restating it.
3. Fill the template. Keep it under 120 lines. "Considered Options" must
   list at least two real alternatives with the reason each lost. State the
   license consequence explicitly when any code or weights are involved.
4. Set `status: proposed` unless the user says it is already decided.
5. Add a one-line entry to `docs/adr/README.md` (create it if missing).
6. Do not change code in the same turn; report the path and stop so the
   user can review the ADR first.

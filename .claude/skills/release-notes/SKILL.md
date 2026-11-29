---
name: release-notes
description: Draft GitHub Release notes and the CHANGELOG entry for a version from Conventional Commits since the last tag. Use when cutting a release or when asked what changed since vX.Y.Z.
argument-hint: [new-version]
disable-model-invocation: true
allowed-tools: Read, Bash(git log *), Bash(git tag *), Bash(git describe *), Bash(gh pr list *)
---

# Release notes for $0

Last tag: !`git describe --tags --abbrev=0 2>/dev/null || echo "(none)"`

Commits since then:
!`git log "$(git describe --tags --abbrev=0 2>/dev/null || git rev-list --max-parents=0 HEAD)..HEAD" --no-merges --pretty='- %s (%h)'`

Produce two things:

1. `CHANGELOG.md` entry in Keep a Changelog style, grouped by
   Added / Changed / Fixed / Security / Removed, derived from commit types
   (`feat` -> Added, `fix` -> Fixed, `perf` -> Changed, `sec`/`deps` with
   RUSTSEC -> Security). Drop `chore`, `ci`, `docs` unless user-visible.
   Write for users, not contributors: what they will notice.
2. GitHub Release body: 2–4 sentence summary, the grouped list, a
   "Privacy & licensing" paragraph that states which models are bundled and
   their licenses (read `models/MANIFEST.toml`), the SHA-256 and minisign
   verification instructions, and platform install notes (macOS system
   extension approval, Windows driver registration, Linux v4l2loopback).

Do not create the tag or the release; print both texts for review.

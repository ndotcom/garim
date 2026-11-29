---
name: license-check
description: Audit code and model licenses against GPL-3.0-or-later policy. Runs cargo deny, cargo about and the models/ manifest check, then reports violations. Use before a release, after adding dependencies, or when anything under models/ changes.
disable-model-invocation: true
allowed-tools: Read, Glob, Grep, Bash(cargo deny *), Bash(cargo about *), Bash(cargo tree *), Bash(cargo metadata *), Bash(bash ${CLAUDE_SKILL_DIR}/scripts/check-model-licenses.sh *)
---

# License check

Run these in order and collect the output; do not fix anything yet.

1. `cargo deny check licenses bans sources` — policy is `deny.toml`
   (allowlist in `.claude/rules/licensing.md`). `advisories` is CI-only
   because it needs the network.
2. `cargo about generate about.hbs -o /tmp/garim-third-party.html` — fails
   when a crate's license text cannot be resolved; note the crate.
3. `bash ${CLAUDE_SKILL_DIR}/scripts/check-model-licenses.sh models` —
   verifies every `models/<name>/` has `LICENSE`, `MODEL_CARD.md`, an entry
   in `models/MANIFEST.toml`, a matching SHA-256, and a license on the
   bundle allowlist.
4. `git diff --name-only origin/main...HEAD -- '*.rs' '*.swift' '*.cpp'`
   and grep new files for missing SPDX headers or foreign copyright headers
   not listed in `THIRD_PARTY.md`.

Report as a table: item, license, verdict (OK / needs exception / forbidden),
evidence (command + line). For anything not OK, propose the smallest fix
(replace crate, move weights to opt-in download, add THIRD_PARTY.md row) and
whether an ADR is needed. Never edit `deny.toml` exceptions or `models/`
yourself.

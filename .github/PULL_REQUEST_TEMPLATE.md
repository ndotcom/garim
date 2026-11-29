## What and why

<!-- One paragraph for a reader who has not seen the issue or the conversation. -->

Closes #

## Red team

<!-- For each of the three red teams (plan, design, implementation): the findings and what was done about each. -->

## Checklist

- [ ] Plan, design and implementation were each red-teamed and no blocker is open (`.claude/rules/workflow.md`)
- [ ] `cargo fmt --all`, `cargo lint`, `cargo nextest run --workspace` pass locally
- [ ] Invariants hold: cover policy (ADR-0004) respected, errors never pass the raw frame; no new network; nothing persists images
- [ ] New or changed dependencies pass `cargo deny check`; copied code is listed in `THIRD_PARTY.md`
- [ ] `models/` untouched, or MANIFEST.toml + LICENSE + MODEL_CARD.md updated and `/license-check` run
- [ ] Architectural change has an ADR in `docs/adr/` (or none needed)
- [ ] User-visible change has a CHANGELOG entry

## AI assistance disclosure

<!-- State whether and how an agent was used. The human author must have read and understood every line. -->

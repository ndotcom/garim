# Development flow (always loaded)

Every development task goes through six stages in this order:

**Plan → Red team → Design → Red team → Implement → Red team**

No stage is skipped and none is reordered. A small task has short stages
(a few lines each); it does not have fewer stages. A stage starts only
when the red team before it has been closed.

This covers any change to code, tests, build files, drivers, CI or bundled
assets. Text-only work (docs, ADRs, rule files) is outside it.

## The stages

| Stage | Who | Produces |
| --- | --- | --- |
| 1. Plan | Orchestrator | The problem in one paragraph, what is in and out of scope, the files and crates touched, the order of work, the tests that will prove it, the rules and ADRs that apply, the precedents researched for every hard call, open questions |
| 2. Red team the plan | `red-team` worker | Findings against the plan |
| 3. Design | Orchestrator | Types and function signatures, state transitions, where every error goes (`Neutral` / `Holding`), threading and buffers on the hot path, platform differences, the test list by name, the precedents behind every hard call, whether an ADR is needed |
| 4. Red team the design | `red-team` worker | Findings against the design |
| 5. Implement | `implementer` worker(s) | The diff, test-first, with commands and results |
| 6. Red team the implementation | `red-team` worker, plus `privacy-reviewer` and `license-auditor` where `orchestration.md` calls for them | Findings against the diff |

An architectural change still needs its ADR (`/adr`) before stage 5; the
ADR is part of the design and is red-teamed with it.

## What a red team does

A red team tries to make the work fail. It does not confirm, summarise or
improve style.

- It is a worker that did not write the thing it attacks, started fresh
  for each stage and given the artifact itself (plan, design, or diff),
  never the author's opinion of it.
- Plan: is this the right problem; what is missing; which rule, invariant
  or licence does it collide with; what is larger than it needs to be;
  what cannot be tested as planned; what simpler route exists.
- Design: which input, timing or failure breaks it; which error path
  reaches the raw frame; races, blocking and per-frame allocation; misuse
  the API allows; platform cases that differ; tests that would pass on a
  wrong implementation.
- Implementation: read the whole diff and the saved output of the test
  runs (it builds nothing itself; it may run a narrow test it names when
  the builder is handed to it: `engineering.md`, "How often to build and
  test"), and look for a case
  that fails: model returns nothing, model errors or times out, device
  change mid-frame, empty and oversized inputs, the invariants in
  `privacy-invariants.md`. It names tests that should exist and do not.
- At every stage: a hard call (see "Precedent before judgement" in
  `engineering.md`) decided without cited precedent from other projects is
  a blocker, and so is a citation that does not say what it claims.
- Each finding is a **blocker**, a **warning** or a **note**, with the
  evidence (file:line, a command and its output, or the concrete input)
  and the smallest fix. "Looks fine" is not a result: a red team that
  finds nothing lists what it tried.
- It does not edit files.

## Closing a red team

- Every blocker is fixed by the author of that stage and the fix is shown
  to a red team again. The stage is closed when no blocker remains.
- Every warning is either fixed or answered in one line saying why not.
- The orchestrator does not overrule a blocker on its own. If it thinks a
  blocker is wrong, the user decides.
- After stage 6 the orchestrator runs `/check` itself. Only then is the
  task reported as done.

## What the user sees

The report for a task shows the plan, the design, and for each of the
three red teams: the findings, and what was done about each. A pull
request carries the same under "Red team" in its description.

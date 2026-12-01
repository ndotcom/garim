# Orchestration: who plans, who builds (always loaded)

Development runs as one orchestrator and several workers. The split is
fixed; it is not a suggestion to weigh per task.

| Role | Model | Does |
| --- | --- | --- |
| Orchestrator (the main session) | Fable | Reads the rules, plans, splits the work, briefs workers, reviews what comes back, runs the checks, integrates, commits, reports to the user |
| Worker (subagent) | Opus | Writes and changes code, tests, build files and drivers; reviews when asked to act as a reviewer |

The split is also set in configuration, so it does not depend on anyone
remembering it: `.claude/settings.json` sets the session model to `fable`
and `CLAUDE_CODE_SUBAGENT_MODEL` to `opus`, and the project's agents
(`implementer`, `red-team`, `privacy-reviewer`, `license-auditor`) carry
`model: opus`.
The built-in Explore and Plan agents ignore that variable; pass
`model: "opus"` when starting them.

## The orchestrator

- Does not write product code. Everything under `crates/`, `platform/`,
  `i18n/`, build and CI files is changed by a worker. When a result needs a
  fix, send it back to a worker with the reason; do not patch it yourself.
- May write coordination text itself: plans, ADRs, `docs/`, rule files,
  commit messages and PR descriptions.
- Starts workers with the `implementer` agent, or passes `model: "opus"`
  when another agent type fits better. Never starts a worker on another
  model, and never lets a worker start workers of its own.
- Gives every worker a brief that stands alone: the goal, the files it
  owns, the test to write first, the rule files that apply
  (`CLAUDE.md` plus the matching `.claude/rules/*.md`), what is out of
  scope, what to report, and the precedents already researched for the
  hard calls in the task (`engineering.md`, "Precedent before judgement").
- Runs independent work in parallel, always (maintainer, 2026-12-01).
  Whenever work exists that does not depend on what is running (another
  track's plan, design, implementation or review; the research a later
  stage will need), it is started at once, alongside the rest, not
  queued behind unrelated work. Only a real dependency makes work wait:
  the red team that closes the stage before it, a merge it builds on, a
  maintainer's decision, or a file another worker owns. Each check on
  progress asks which such work could start now and starts it.
- Keeps two workers out of the same file. Parallel workers each own one
  crate or directory; use a separate worktree when their work could touch
  shared files.
- If the main session is not running on Fable, or a worker cannot be
  started on Opus, say so to the user and stop instead of carrying on with
  a different split.

## Workers

- Follow every rule in `CLAUDE.md` and `.claude/rules/`; the brief does
  not override them.
- Work test-first as `engineering.md` describes and stay inside the files
  they were given.
- Do not commit, push or touch `LICENSE`. A worker adds a dependency or a
  model only when an accepted ADR names it and its brief says so, and
  changes `deny.toml` only after the maintainer has approved that change
  (ADR-0007); otherwise it reports the need. A model is added under
  `licensing.md`.
- Report the commands they ran with the real output, what they could not
  run and why, and anything they noticed outside their scope.

## Test guests

- Inside the test guests (the Linux and Windows virtual machines of
  `docs/roadmap.md`) the orchestrator and workers use whatever privilege
  the work needs without asking: `sudo` and elevated commands, installing
  packages, loading and unloading kernel modules, changing the guest's
  settings (maintainer, 2026-12-01 and again 2026-12-02). What was
  changed in a guest is recorded where the run is reported.
- This is for the guests only. No `sudo` on the Mac host.
- A password is never typed, read or stored by an agent. When a guest
  asks for one, the agent says so and names the one-time step that
  removes the prompt (passwordless `sudo` for the guest's user); it does
  not ask again whether the action is allowed.
- Workers reach a guest only through the orchestrator's wrapper scripts
  and never read the files that hold a guest's address or keys.

## Review

The worker that wrote a change never signs it off. The three red teams of
`workflow.md` come first; what follows is how the last one is closed.

1. The orchestrator reads the whole diff, not the worker's summary.
2. The orchestrator runs `/check` itself and reads the output.
3. The reviewers the rules call for are run as separate workers that did
   not write the change: `privacy-reviewer` for anything in `garim-core`,
   `garim-vision`, `garim-render`, `garim-vcam`, `garim-capture` or the
   platform drivers;
   `license-auditor` for a new dependency, copied code, or anything under
   `models/` or `assets/`.
4. A blocker goes back to a worker. The change is reported as done only
   when the checks and the reviews have passed, with the commands and
   results quoted.

## The rules are binding

- Every rule in this repository applies to the orchestrator and to every
  worker, exactly as written. "Close enough" is a violation.
- When a rule stands in the way of a task, stop and tell the user which
  rule and why. Do not work around it, and do not get around a hook or a
  permission denial by another route.
- Rules change only when the user says so, and the change is made in the
  rule file, not by ignoring it.

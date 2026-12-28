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

## Lanes: several sessions (maintainer, 2026-12-02)

Development may run as several Claude Code sessions at once: one
**coordinator** and one **lane session** per lane. `docs/lanes.md` names
the lanes, the paths each owns and the session that holds each.

- A lane session is the orchestrator of its lane: everything this file
  and `workflow.md` say of the orchestrator holds for it inside its
  lane (it plans, designs, runs the three red teams and the reviewers,
  starts workers on Opus, writes no product code itself, runs `/check`,
  opens its pull requests and merges them when `ci-ok` and the reviews
  have passed).
- A lane session changes only the paths its lane owns. A change it
  needs elsewhere (another lane's path or a shared file) is asked of
  the coordinator in a message that says what and why; it does not
  make the change itself. The shared files are: the root `Cargo.toml`
  and `Cargo.lock`, `deny.toml`, `about.toml`, `clippy.toml`,
  `.github/`, `scripts/`, `CLAUDE.md`, `.claude/`, `docs/` (ADRs, the
  roadmap, the UI specification), `garim-core`, `garim-vision`,
  `garim-render`, `garim-vcam`'s traits, and in `garim-capture` every
  file outside the lane's own backend directory. A dependency line a
  lane's accepted design needs in the root `Cargo.toml` is the one
  shared change a lane makes in its own pull request; it tells the
  coordinator, who orders the merges.
- By the owner's leave (maintainer, 2026-12-03): a session, a lane's or
  the coordinator's, may change lines in a path another lane owns when
  that lane's session has said yes to that change, named by file and by
  what changes, and reads the hunk before the merge. The leave is for
  that one change; it is asked and given in messages, and the pull
  request says who gave it. Without it the rule above holds. The
  coordinator's shared files stay the coordinator's to change.
- The coordinator owns the shared files, the roadmap and the ADRs,
  decides the order of merges where two lanes meet, keeps the lanes'
  work from colliding, and is the one voice to the maintainer: a lane
  session sends its questions for the maintainer, and what it found
  that the maintainer should know, to the coordinator, with its
  recommendation and the precedents. A lane session answers the
  maintainer directly only when the maintainer writes to it.
- Each test guest belongs to one lane (`docs/lanes.md`); another
  session does not use it.
- A session removes the build output of its own work when that work has
  merged or is abandoned: the `target` directory of that one worktree,
  named exactly, with `rm -r` and no force option (maintainer,
  2026-12-02). Later the same day the maintainer widened this ("지워도
  동작에 무리없으면 알아서 지워": what can be removed without harm to
  anything that works may be removed without asking). A session may
  also remove, after looking at what is there: build output anywhere in
  the repository's checkouts (a `target` directory, the main checkout's
  included) that no running process is using; and the finished work
  directories of its OWN scratch directory. Still not removed that way:
  a worktree itself; another session's scratch directory or worktree
  (that session is asked to clean its own); another project's
  directories; anything under `~/.garim-notes`
  or `~/.garim-vm`; the only copy of a result. Every removal names its
  path literally and in full, with `rm -r` and no force option, and is
  reported with what it freed. `cargo clean` and a forced recursive
  delete stay blocked by the project's hook, and a hook's or a safety
  check's refusal is never worked around.
- A worktree that is clean and whose branch has a merged pull request
  may be removed by any session (maintainer, 2026-12-15: "병합 끝난
  작업폴더는 그냥 지워"), with plain `git worktree remove <path>` and no
  force option: git itself refuses one with uncommitted or untracked
  files, and such a refusal is reported and the worktree left; one that
  holds ignored files (build output, caches) is looked at first, since
  git removes those without a word. Never
  with `rm`, never one a process is using, and a locked worktree is
  unlocked only by the session that holds it. The branch is not deleted
  by this. Every other worktree stays its session's to remove.
- A lane session reports to the coordinator when a pull request
  merges (one paragraph for the roadmap), when it is blocked, and when
  its lane's queue is empty. It does not go idle with work left in its
  lane that needs nobody else.
- The rule on precedent, the six stages, the invariants and every
  other rule apply in each session exactly as written.

## Test guests

- Inside the test guests (the Linux and Windows virtual machines of
  `docs/roadmap.md`) the orchestrator and workers use whatever privilege
  the work needs without asking: `sudo` and elevated commands, installing
  packages, loading and unloading kernel modules, changing the guest's
  settings (maintainer, 2026-12-01 and again 2026-12-02). What was
  changed in a guest is recorded where the run is reported.
- This is for the guests. On the Mac host an agent may change system
  settings and click system prompts for Garim's work (maintainer,
  2026-12-03; `engineering.md`, "Development with a real camera");
  `sudo` there asks for a password, which no agent types. An
  agent may also install what a measurement or a check needs at user
  level into a scratch directory outside the repository (a Python
  virtual environment, a downloaded benchmark set), recorded with
  versions and removed when the work is done; nothing is installed
  system-wide without the maintainer.
- A password is never typed by an agent, and the maintainer's and the
  Mac's are never read or stored either (a guest's own credentials: the
  last item of this list). When a guest
  asks for one, the agent says so and names the one-time step that
  removes the prompt (passwordless `sudo` for the guest's user); it does
  not ask again whether the action is allowed.
- Workers reach a guest only through the orchestrator's wrapper scripts
  and never read the files that hold a guest's address or keys.
- The guests are the sessions' to do with as the work needs (maintainer,
  2026-12-02, evening, asked to have it written down: "게스트는 네
  맘대로 해도 돼", and then: "게스트는 애초에 네가 만든거고 메인pc랑
  관계가 없어. 네가 비번을 읽든 말든 위험이 없다고. 삭제해도 되고
  알아서 모든걸 다 해도 돼"). The guests were made by the sessions and
  hold nothing of the maintainer's. So, without asking: a desktop
  session of a guest may be brought up without the maintainer
  (automatic log-on, a local test account); a guest may be rebooted,
  changed, rebuilt, and deleted with its disk and image, by the lane it
  belongs to or by the coordinator, the path named literally and in
  full with `rm -r` and no force option, after looking at what is there
  and after whatever result only it holds has been copied out; and a
  guest's own credentials may be read and used by the session that
  works in it. Each such step is recorded where the run is reported.
  Two limits remain, and they are the agents' own, not the
  maintainer's: an agent does not type a password into a log-in prompt
  (it makes the prompt unnecessary instead: keys, automatic log-on, an
  account without a password), and a guest's credentials are never
  printed, logged or put into the repository, an issue or a pull
  request. A guest still belongs to its lane, and nothing of this
  reaches the Mac host beyond what is said above: no password of the
  maintainer's or of the Mac is ever handled.
- Inside a test guest a session may download what the work needs,
  through the guest's browser or any other way, and install or start
  it there, without asking the maintainer, each time or ever again
  (maintainer, 2026-12-23, asked to allow one such download in the
  Windows lane's session: "세션에 허락 안하고 내가 그냥 허락할게 문서
  바꿔", and then, of this paragraph: "그럼 범위를 넓혀줘 최대한").
  This is their standing word, given once for every session and every
  guest, so that no session asks them for it again: Garim's own
  release files and build artifacts from `github.com/ndotcom/garim`;
  the operating system's and its vendor's own files and tools;
  development tools, runtimes, drivers and test programs from their
  publisher's own address or the system's package source; pages a
  test needs to open. A guest holds nothing of the maintainer's and
  may be rebuilt, which is why this is theirs to give so widely. What
  stays, and is the agents' own: a file whose publisher is not known,
  or that comes from an address other than its publisher's, is not
  started; where a hash or a signature is published it is compared
  first; a consent prompt is answered by a click and a password
  prompt is cancelled at once; no account is made and no licence
  accepted without the maintainer; nothing fetched in a guest is
  brought to the Mac host or into the repository; what was fetched
  and what was left installed is recorded where the run is reported.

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

## When CI's macOS job gets no runner (maintainer, 2026-12-03, 2026-12-22 and 2026-12-28)

GitHub's hosted macOS runners are at times not assigned: the job ends
cancelled with no step run and the annotation "The job was not acquired
by Runner of type hosted even after multiple attempts". That is a runner
error, not a failing test.

- Where a run on the development Mac can stand in for such a job, it
  does, at once: the job is not re-requested first and is not waited
  for (maintainer, 2026-12-28, after a day on which the hosted macOS
  job went unassigned in nearly every run: "맥에서 실행하고 있다면,
  로컬맥으로 갈음이 가능한 상황에서는 최대한 로컬맥을 쓰자"; entered by
  the coordinator that day; wording to be reviewed by them. Until then
  the job was re-requested once first, and the Mac stood in only when it
  again had no step run or had waited an hour). "Can stand in" is the
  conditions below, all of them; a job that is still queued with no
  runner assigned and no step run counts as one that has no step run.
  A job that ran and failed is never re-run into green and never stood
  in for.
- Where the Mac cannot stand in (a job whose steps the Mac cannot run:
  another system's job, a release job), the job is re-requested once
  (`gh run rerun --job <id>`, that job only), and the pull request says
  so in a comment.
- The stand-in: a run on the development Mac stands in for the macOS
  job and the pull request is merged over the red check (maintainer,
  2026-12-03: "배정이 너무 안되면 2번까지는 고려 허용"; 2026-12-22, asked
  whether a merge with `--admin` is then allowed: "어드민이라도 해서 하는게
  나을 것 같아 이렇게 안되는 상황이면"). The conditions (the coordinator's,
  entered on 2026-12-22; wording to be reviewed by the maintainer), all of
  them:
  - only the coordinator does it, per pull request; a lane session asks
    the coordinator;
  - the macOS job has no step run in every attempt (never a job that ran
    and failed, never a job that ran and was cancelled mid-way);
  - every other check of that head has passed;
  - the macOS job's steps were run on the development Mac on that exact
    head and passed: `cargo fmt --all --check`, `cargo lint`, and the whole
    workspace's tests, with no FAIL, LEAK or TIMEOUT line; what could not
    be run locally is named;
  - a comment on the pull request carries the job's annotation, the
    commands and their results, and the head;
  - then `gh pr merge <n> --squash --admin`, and nothing else is merged
    that way.
  On 2026-12-22 (#920, #923) the repository's ruleset refused it
  ("Repository rule violations found: Required status check "ci-ok" is
  failing"): its bypass list did not include the administrator. On
  2026-12-24 the maintainer had that bypass added, for pull requests
  only (asked how it is set and whether an agent can set it by CLI, and
  told that it can but that they should: "네가 해"): the ruleset
  `main: pull request, CI, no force-push, no deletion` lists
  "Repository admin" with the mode "for pull requests only"; its rules
  and the two tag rulesets were not changed. First used for #939 that
  day. That one change was made by the coordinator on that word; it is
  not a leave to change a ruleset again.
- This Mac is not registered as a runner (the repository is public;
  maintainer, 2026-12-03).
- It does not reach the release workflows: their macOS jobs sign and
  notarise with secrets that exist only there, so a run without a runner
  is re-requested and waited for.
- Outside this case `--admin` is not used, and no protection setting of
  the repository is changed by an agent without the maintainer's word
  for that change.

## The rules are binding

- Every rule in this repository applies to the orchestrator and to every
  worker, exactly as written. "Close enough" is a violation.
- When a rule stands in the way of a task, stop and tell the user which
  rule and why. Do not work around it, and do not get around a hook or a
  permission denial by another route.
- Rules change only when the user says so, and the change is made in the
  rule file, not by ignoring it.

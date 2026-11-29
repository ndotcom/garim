# Survey: configuring a Rust desktop project for Claude Code (Nov 2026)

Scope: what the official docs say today, what high-quality Rust projects
actually ship, and why each file in this directory looks the way it does.
All syntax below was checked against the docs on 2026-11-29; the schema has
moved several times in 2025–26, so the doc URLs are the source of truth.

## 1. Official guidance (code.claude.com)

| Topic | What the docs say now | URL |
| --- | --- | --- |
| CLAUDE.md | `./CLAUDE.md` or `./.claude/CLAUDE.md`; target **under 200 lines**; "only what Claude can't find by reading the repo"; `@path` imports (max 4 hops, cost context like inline text); HTML comments stripped; `CLAUDE.local.md` gitignored; `/doctor prompt-audit` finds stale/conflicting rules. `AGENTS.md` is read only when no CLAUDE.md exists (v2.1.277+); `CLAUDE.md` containing just `@AGENTS.md` is the documented way to share one file with other agents. | https://code.claude.com/docs/en/memory |
| `.claude/rules/` | Markdown files, discovered recursively; frontmatter has **one** field, `paths:` (YAML list or comma string of globs relative to the `.claude` parent; brace expansion allowed). Rules without `paths` load at launch like CLAUDE.md; with `paths` they load when Read/Write/Edit (or `cat`/`head`) touches a matching file. Unknown fields are ignored silently. | https://code.claude.com/docs/en/memory#organize-rules-with-claude/rules/ |
| settings.json | Scopes: user `~/.claude/settings.json`, project `.claude/settings.json` (commit it), local `.claude/settings.local.json`, managed. Strict JSON, `$schema` = `https://json.schemastore.org/claude-code-settings.json`. Lists (`permissions.allow`…) merge across scopes. Project `allow` rules and `env` wait for workspace trust; `deny`/`ask` apply immediately. `permissions.defaultMode: auto|bypassPermissions` is ignored from project files. `includeCoAuthoredBy` deprecated in favour of `attribution`. | https://code.claude.com/docs/en/settings, https://code.claude.com/docs/en/settings-reference, https://code.claude.com/docs/en/settings-example |
| Permission rules | `Bash(cargo fmt *)` (space before `*`, matches the bare command too) ≡ `Bash(cargo fmt:*)`; compound commands split on `&& || ; \|` and every part must be allowed; wrappers `timeout`/`nice`/`env VAR=` stripped; Bash deny rules are not a security boundary (`/bin/rm`, `sh -c`). File rules: `Read(./.env)`, `Edit(/src/**)` (project-relative), `//abs`, `~/home`; `Write`/`NotebookEdit` paths are expressed as `Edit(...)`. `WebFetch(domain:docs.rs)`. Built-in read-only set (`ls`, `cat`, `git status`…) needs no rule. | https://code.claude.com/docs/en/permissions |
| Hooks | Events now include `SessionStart`(matcher `startup\|resume\|clear\|compact\|fork`), `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`, `SubagentStop`, `Notification`, `FileChanged`, `PreCompact`… Schema: `"hooks": {"Event": [{"matcher": "Edit\|Write", "hooks": [{"type": "command", "command": "...", "args": [], "timeout": 30, "if": "Edit(*.rs)", "async": true}]}]}`. Matcher = tool name (regex if it has special chars). Input is JSON on **stdin** (`tool_input.file_path`, `tool_input.command`, `stop_hook_active`); exit 0 = ok (stdout parsed as JSON or added as context on some events), exit 2 = block with stderr as reason, other = non-blocking error. Use `${CLAUDE_PROJECT_DIR}` for script paths and exec form (`args: []`). Stop hooks are capped at 8 consecutive blocks. Official formatter example: `f=$(jq -r '.tool_input.file_path') && npx prettier --write "$f"`. | https://code.claude.com/docs/en/hooks, https://code.claude.com/docs/en/hooks-guide |
| Skills | `.claude/skills/<name>/SKILL.md`; frontmatter: `name`, `description` (+`when_to_use`), `argument-hint`, `arguments`, `disable-model-invocation`, `user-invocable`, `allowed-tools`, `disallowed-tools`, `model`, `effort`, `context: fork`, `agent`, `paths`, `hooks`, `shell`. `$ARGUMENTS`, `$0`/`$1`, `${CLAUDE_SKILL_DIR}`, and `` !`cmd` `` dynamic injection. **Commands were merged into skills**: `.claude/commands/*.md` still work, but new work should be a skill. Keep SKILL.md < 500 lines; description/when_to_use truncated at 1,536 chars. | https://code.claude.com/docs/en/skills |
| Subagents | `.claude/agents/<name>.md`; required `name`, `description`; optional `tools` (comma list or YAML list), `disallowedTools`, `model` (`sonnet\|opus\|haiku\|inherit\|<id>`), `permissionMode`, `maxTurns`, `skills`, `hooks`, `memory`, `color`, `background`, `isolation: worktree`, `omitClaudeMd`. Body = system prompt. "Use proactively" in description encourages delegation. | https://code.claude.com/docs/en/sub-agents |
| MCP | Project file `.mcp.json` `{"mcpServers": {"name": {"type": "stdio\|http", "command"/"url", "args", "env", "headers"}}}` with `${VAR}`/`${VAR:-default}` expansion; interactive sessions prompt before trusting project servers; `enableAllProjectMcpServers` / `enabledMcpjsonServers` / `disabledMcpjsonServers` in settings. | https://code.claude.com/docs/en/mcp |
| Sandbox | `"sandbox": {"enabled": true, "filesystem": {...}, "network": {"allowedDomains": [...]}, "excludedCommands": [...]}`; macOS Seatbelt, Linux/WSL2 bubblewrap+socat; **no native Windows**. | https://code.claude.com/docs/en/sandboxing |
| GitHub Action | `anthropics/claude-code-action@v1`; secret `ANTHROPIC_API_KEY` **or** `CLAUDE_CODE_OAUTH_TOKEN` (`claude setup-token`); job permissions `contents: write, pull-requests: write, issues: write, id-token: write, actions: read`; no `prompt` ⇒ interactive `@claude` mode, `prompt` ⇒ automation; `claude_args` carries CLI flags (`--max-turns`, `--allowedTools`); review via `code-review@claude-plugins-official` plugin with `--comment`. Fork PRs get no secrets. | https://code.claude.com/docs/en/github-actions, https://github.com/anthropics/claude-code-action |
| Best practices | Now a docs page (the 2025 engineering blog post redirects there). Core split: non-deterministic (CLAUDE.md, skills) vs deterministic (hooks, deny rules, CI). "If you keep adding emphasis to a CLAUDE.md line and Claude still misses it, that's a sign the line belongs in a hook." Keep CLAUDE.md to: how to verify work, where the code is misleading, decisions not in the repo, anything corrected twice. Plan mode, `/clear`, subagents/worktrees for parallel work. | https://code.claude.com/docs/en/best-practices |

Also consulted: Anthropic's `anthropics/skills` (SKILL.md structure: imperative body, `references/`, `scripts/`, progressive disclosure) and `anthropics/claude-plugins-official` (plugin layout; third-party submissions moved to claude.ai/directory).

## 2. What real Rust projects ship (checked via raw.githubusercontent.com and GitHub code search)

| Project | Files | Notable content |
| --- | --- | --- |
| astral-sh/ruff | `CLAUDE.md` = `@AGENTS.md`; `AGENTS.md` (242 lines); `.claude/settings.json` (SessionStart hook dispatching to a web-specific script; plugin marketplace from `.agents`); `rustfmt.toml`, `clippy.toml` (`disallowed-methods` with reasons), pinned `rust-toolchain.toml`, `.editorconfig` | Very concrete nextest commands with snapshot env vars; "write for human readers" section; threat-model files for reviews. https://github.com/astral-sh/ruff |
| astral-sh/uv | `AGENTS.md` (49 lines) | Pure ALWAYS/NEVER/PREFER bullets; `#[expect]` over `#[allow]`; `cargo update --precise`; never assume clippy warnings are pre-existing. https://github.com/astral-sh/uv |
| zed-industries/zed | `AGENTS.md` (190 lines), `clippy.toml` with `disallowed-methods`, `rustfmt.toml` | Rust guidelines + GPUI primer + a "Rules Hygiene" section: rules must be non-obvious, repeated, actionable; "traps to avoid, not maps to follow"; propose additions in PR description, not inline. https://github.com/zed-industries/zed |
| gfx-rs/wgpu | `AGENTS.md` (source of truth), `CLAUDE.md` generated copy via `cargo xtask sync-repo-files` | Safety boundaries per crate, nextest `-E` filter cheat-sheet, no fully agentic PRs, disclosure checklist. https://github.com/gfx-rs/wgpu |
| rust-lang/rust-analyzer | `CLAUDE.md` (60 lines) + `AI_POLICY.md` | Pointers to docs instead of restating; "treat new `pub` items and dependencies as architectural changes"; key invariants section. https://github.com/rust-lang/rust-analyzer |
| rerun-io/rerun | `AGENTS.md` (257 lines), `.mcp.json` (egui-mcp UI driver), `deny.toml`, `clippy.toml` (msrv, disallowed macros/methods) | Long-running commands guidance for agents, MCP to drive a running egui app, `deny.toml` with reasoned `[bans].deny` incl. "GPL-3.0 only in tests". https://github.com/rerun-io/rerun |
| denoland/deno | `CLAUDE.md` (433 lines) | Full dev guide incl. git workflow (no force push, no drive-by changes). https://github.com/denoland/deno |
| tracel-ai/burn | `CLAUDE.md` = `@AGENTS.md`; `AGENTS.md` (159 lines); `deny.toml` | Architecture map + validation steps. https://github.com/tracel-ai/burn |
| nushell/nushell | `AGENTS.md` (24 lines) | "No GPL deps (MIT, Apache, CC0 only)", don't `cargo clean`, run CI's clippy alias before handing off. https://github.com/nushell/nushell |
| biomejs/biome | `AGENTS.md` (88 lines) + `.agents/skills/` | Skills referenced from AGENTS.md; evidence requirement; conventional-commit titles. https://github.com/biomejs/biome |
| nextest-rs/nextest | `.claude/settings.json` | Allowlist of `Bash(cargo nextest run:*)`, `Bash(cargo clippy:*)`, `gh … view`, `Skill(prepare-changelog)`. https://github.com/nextest-rs/nextest |
| noir-lang/noir | `.claude/settings.json` | PostToolUse `Edit\|Write` → `cargo fmt -- "$FILE"` when `*.rs`; PreToolUse runs repo pre-commit before PR creation. https://github.com/noir-lang/noir |
| trailofbits/coop | `.claude/settings.json` | Exhaustive read-only allowlist (`git`, `gh`, `cargo deny check:*`, `cargo tree`, `actionlint`, `shellcheck`). https://github.com/trailofbits/coop |
| sigp/lighthouse | `.claude/settings.json` | PostToolUse reminder echo "Run cargo fmt --all && make lint-fix" (nudge instead of running). https://github.com/sigp/lighthouse |
| rizsotto/Bear (GPL-3.0-or-later, Rust) | `.claude/rules/rust.md` with `paths: ["**/*.rs"]` | SPDX header rule, thiserror/anyhow split, `#[allow(..., reason)]`. Closest analogue to Garim's licensing situation. https://github.com/rizsotto/Bear |
| pykeio/ort, meilisearch, (parts of) turborepo/nushell | `AGENTS.md` | **Anti-agent** notices ("this project does not allow AI-generated code", no-agents.md initiative). Worth knowing: `ort` is Garim's inference runtime, so contributions upstream must be human-authored. |
| anthropics/claude-code | `CLAUDE.md` (40 lines) | Only CI hardening rules for workflows that run Claude (egress firewall runner, `--permission-mode auto`, minimal `permissions:`). https://github.com/anthropics/claude-code |

GitHub code search (`gh api search/code`) on 2026-11-29: ~1,400 repos have
`.claude/rules/*.md` with `paths:` frontmatter; ~1,200 `.claude/settings.json`
files mention `cargo fmt`; ~425 run `cargo clippy` from a PostToolUse hook; ~440
`.claude/skills/*/SKILL.md` mention `cargo nextest`. So: rules dirs, fmt hooks
and skills are mainstream; clippy-in-hook exists but is less common (slow).

### Widely used vs idiosyncratic

- **Widely used**: short root instructions (<100 lines) that point to docs;
  ALWAYS/NEVER bullets; exact test/lint commands incl. single-test form;
  `cargo nextest`; `#[expect]`; "no `cargo clean`"; "never force-push /
  `--no-verify`"; `Edit|Write` → formatter hook; allowlist of `cargo *` and
  read-only `git`/`gh`; `deny.toml` with reasoned bans; `rustfmt.toml` with
  `style_edition = "2024"`; `.editorconfig`; conventional-commit titles;
  AI-disclosure in PR template.
- **Idiosyncratic / avoided here**: honeypot rules that make agents write
  marker files (zed, turborepo, nushell); generated CLAUDE.md copies synced by
  xtask (wgpu) — fine, but Garim has no xtask yet; MCP servers for UI driving
  (rerun) — revisit when the egui app exists; per-crate `AGENTS.md` nesting
  (zed) — premature for an empty workspace.

## 3. Rust-specific agent ergonomics (sources)

- Deterministic output: `CARGO_TERM_COLOR=never` in the agent's `env`
  (cargo reads it; https://doc.rust-lang.org/cargo/reference/environment-variables.html),
  `--message-format=short` for compact diagnostics, `RUST_BACKTRACE=1`.
- Test runner: cargo-nextest (ruff, wgpu, rerun, nextest). CI profile
  `fail-fast = false`, retries; install with `taiki-e/install-action`.
  https://nexte.st/docs/configuration/
- Lint gate: `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  (universal). Only ~⅓ of hook users run it in a hook; we run it in a `Stop`
  hook guarded by "any `.rs` changed" and `stop_hook_active`, because a
  PostToolUse clippy on every edit is too slow and noisy.
- Speed: sccache (`build.rustc-wrapper`) and mold (`-C link-arg=-fuse-ld=mold`
  on Linux) per cargo's build-performance guide
  (https://doc.rust-lang.org/cargo/guide/build-performance.html) — left
  commented in `.cargo/config.toml` because they are per-machine choices.
- License compliance: cargo-deny v2 `[licenses]` (`allow` list; old
  `deny/copyleft` keys removed; https://embarkstudios.github.io/cargo-deny/checks/licenses/cfg.html),
  `EmbarkStudios/cargo-deny-action@v2`; cargo-about for shipped license texts
  (https://embarkstudios.github.io/cargo-about/).
- Release: cargo-dist (`dist`) auto-generates `release.yml` from `dist init`
  and merged Astral's fork back in 0.29 (2025-07), but it is CLI-oriented and
  does not assemble a signed `.app` with a system extension (also noted in
  `reports/*.md` §6), so `release.yml` here is a matrix skeleton instead.
- Multi-language repos (Swift + C++ + Rust): no surveyed Rust repo ships
  Swift system-extension code; closest patterns are rerun (Python/C++/Rust
  with per-language fmt commands in AGENTS.md) and OBS itself. We describe
  each native component in a path-scoped rule instead of CLAUDE.md.

## 4. Repository hygiene conventions

MADR 4 for ADRs (https://adr.github.io/madr/, template `MIT OR CC0-1.0`,
`NNNN-title.md`); Conventional Commits (https://www.conventionalcommits.org/);
Keep a Changelog; `.editorconfig` as in ruff/rust-analyzer; cargo-deny +
dependabot grouping; PR template with AI-disclosure (wgpu/biome practice).
Pre-commit vs Claude hooks: Claude hooks run only inside Claude Code, so CI
remains the enforcement point; a repo pre-commit framework was **not** added
(nothing to run yet; noir's pattern of invoking `.githooks/pre-commit` from a
PreToolUse hook is the way to add it later).

## 5. Rationale per file in this directory

- `CLAUDE.md` (95 lines) — Mirrors the docs' "what Claude can't see":
  invariants, planned layout, exact commands, conventions, when to ask.
  Korean note because the owner converses in Korean. Everything path-specific
  moved to rules; procedures moved to skills.
- `.claude/settings.json` — Permissions modelled on nextest/coop allowlists
  (`cargo *`, read-only `gh`/`git`, doc domains for WebFetch), `ask` for
  push/run/driver registration, `deny` for force-push, `cargo publish`,
  `curl`/`wget`, secrets, and `Edit` on LICENSE/model assets. `env` sets
  `CARGO_TERM_COLOR=never`. Hooks use exec form with `${CLAUDE_PROJECT_DIR}`
  per the hooks reference.
- `.claude/hooks/session-start.sh` — ruff pattern: cheap context (toolchain,
  branch, missing tools) printed to stdout.
- `.claude/hooks/block-dangerous.sh` — PreToolUse(Bash) exit-2 guard for
  force push, `--no-verify`, `cargo clean`, destructive git, `curl | sh`,
  driver registration. Deliberately small; permissions remain the real gate.
- `.claude/hooks/protect-files.sh` — docs' "protect files" example adapted to
  LICENSE/models so the agent gets an explanation instead of a bare deny.
- `.claude/hooks/rustfmt-on-edit.sh` — noir pattern (single-file rustfmt),
  never blocks, <100 ms.
- `.claude/hooks/stop-clippy-gate.sh` — the deterministic "check before done"
  the best-practices page recommends; guarded to avoid loops and no-ops when
  no Rust changed. Remove if too slow.
- `.claude/rules/privacy-invariants.md` (no `paths`, always loaded) — the
  product's reason to exist, in verifiable statements; also the checklist
  the privacy-reviewer agent uses.
- `.claude/rules/rust.md`, `swift-cmio.md`, `windows-dshow.md`,
  `linux-vcam.md`, `licensing.md` — path-scoped via `paths:` exactly as
  documented; each loads only when touching that language/dir, keeping the
  always-on context small. Content is distilled from the research report.
- `.claude/skills/adr`, `license-check`, `bench`, `release-notes` — four
  procedures that would otherwise bloat CLAUDE.md. `license-check` and
  `release-notes` set `disable-model-invocation: true` (user-triggered, run
  commands); `adr`/`bench` may be auto-invoked. `check-model-licenses.sh` is
  the one deterministic script and is reused by CI.
- `.claude/agents/license-auditor.md`, `privacy-reviewer.md` — read-only
  reviewers with restricted `tools`, "use proactively" descriptions, bounded
  `maxTurns`. Sonnet for the mechanical license audit; `inherit` for the
  judgement-heavy privacy review.
- `.github/workflows/ci.yml` — fmt / clippy / nextest on three OSes /
  cargo-deny / model-license check; pinned to major tags
  (`actions/checkout@v6` as in Anthropic's own example, `dtolnay/rust-toolchain@stable`,
  `Swatinem/rust-cache@v2`, `taiki-e/install-action@v2`, `EmbarkStudios/cargo-deny-action@v2`).
- `.github/workflows/claude.yml`, `claude-review.yml` — the official examples
  with Rust toolchain pre-installed and a cargo allowlist in `claude_args`.
  Secrets documented in-file; none invented.
- `.github/workflows/release.yml` — explicit TODO skeleton; bundles
  `THIRD_PARTY_LICENSES.html` + model licenses (GPL §6 hygiene), drafts the
  release, leaves signing/minisign as named TODOs.
- `rust-toolchain.toml` (stable + components), `rustfmt.toml` (ruff/zed),
  `clippy.toml` (ruff/zed/rerun pattern of `disallowed-*` with reasons; also
  encodes the no-network invariant), `deny.toml` (v2 schema; GPL-3-compatible
  allowlist; GPL-2.0-only and AGPL deliberately absent), `about.toml`,
  `.cargo/config.toml` (aliases `cargo lint`, `cargo t`), `.config/nextest.toml`,
  `.editorconfig`, `.gitignore` (+ `settings.local.json`, `CLAUDE.local.md`).
- `docs/README.md`, `docs/adr/0000-template.md` (MADR 4), `0001`–`0003`
  (GPL-3.0-or-later; Rust core + native drivers; direct distribution) — the
  decisions the research already made, in the format `/adr` will extend.
- `models/MANIFEST.toml`, `THIRD_PARTY.md` — the inventories the licensing
  rule, skill, hook and CI all refer to.
- `.github/PULL_REQUEST_TEMPLATE.md`, `ISSUE_TEMPLATE/`, `dependabot.yml` —
  hygiene; PR template carries the invariant and AI-disclosure checklist.

## 6. Deliberately not included, and why

- **`.mcp.json`** — no server is needed yet (GitHub via `gh`; egui-mcp only
  once the UI exists). Project MCP servers also prompt for trust on every
  clone.
- **`sandbox` block** — valuable, but no native Windows support and needs
  bubblewrap on Linux; a contributor-wide setting would break on Windows
  machines. Recommend per-developer `settings.local.json` for now.
- **`permissions.defaultMode`** — `auto`/`bypassPermissions` are ignored from
  project files anyway; leave mode choice to each developer.
- **`attribution`** — leave the default; the project's PR template asks for
  disclosure instead.
- **PostToolUse `cargo clippy`/`cargo check` on every edit** — slow and
  noisy on a workspace this size; replaced by the guarded Stop hook + CI.
- **PreToolUse hook that runs `cargo deny` when `Cargo.toml` changes** —
  needs network for the registry; left to `/license-check` and CI.
- **`.claude/commands/`** — merged into skills; using skills only.
- **Honeypot/marker-file rules** (zed, turborepo, nushell) — adversarial and
  confusing; wgpu/biome-style disclosure in the PR template instead.
- **Nested per-crate `CLAUDE.md`/`AGENTS.md`** — premature until crates
  exist; `.claude/rules` with `paths` covers the same need today.
- **Pinned exact toolchain version** — ruff/wgpu do it; chose `stable` as the
  task specified and noted the alternative in the file.
- **cargo-dist** — documented above; not suitable for a signed `.app` with a
  system extension.
- **Exact action SHAs** — the GitHub REST API was unavailable in this session
  for release lookups, so major-version tags were used; pin SHAs with
  Dependabot once the repo is live.
- **`CLAUDE.md` as `@AGENTS.md`** — Garim is a Claude Code-first repo and the
  docs now read `AGENTS.md` natively when no `CLAUDE.md` exists; if other
  agents are adopted later, rename to `AGENTS.md` and leave a one-line
  `CLAUDE.md` containing `@AGENTS.md` (ruff/burn pattern).

## 7. Copied-text provenance

- `claude.yml` trigger `if:` block and permissions: anthropics/claude-code-action
  `examples/claude.yml` (MIT).
- `claude-review.yml`: the "Run a skill" example on
  https://code.claude.com/docs/en/github-actions.
- Formatter/protect-files hook shape: https://code.claude.com/docs/en/hooks-guide.
- ADR template: MADR 4 (`MIT OR CC0-1.0`), adapted.
- `.editorconfig`: structure after ruff and rust-analyzer (MIT / Apache-2.0
  OR MIT); content is generic.
Everything else was written for this project.

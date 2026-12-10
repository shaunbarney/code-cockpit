# Agents: how each tool is read

The Jobs list and the Worktrees table are fed by one pipeline that doesn't care
which coding agent an agent is. Each tool has a **collector** that turns its own
files into `Job` rows; a pure **join** (`src/collect/link.rs`) then works out which
worktree each agent is in and what stage every worktree is at.

```
~/.claude/jobs/*       ┐
claude agents --json   ├─► Vec<Job> ─► link(jobs, worktrees) ─► Jobs table
~/.codex/sessions/**   │                                   └──► Worktrees table
~/.grok/sessions/**    ┘
```

Everything is read-only and best-effort: a missing tool, directory or file means
fewer rows, never an error.

## What each tool provides

| | Claude Code | OpenAI Codex | Grok Build |
|---|---|---|---|
| Collector | `collect/jobs.rs`, `collect/agents.rs` | `collect/codex.rs` | `collect/grok.rs` |
| Source | `~/.claude/jobs/*/state.json`, `claude agents --json` | `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, `session_index.jsonl` | `~/.grok/sessions/<cwd>/<id>/{summary,events,updates}`, `active_sessions.json` |
| Name | job name | thread name | generated title |
| Model | newest assistant message in the transcript (`collect/model.rs`) | latest `turn_context` | `summary.json` |
| Working / done | job `state` | turn open / closed + whether a process holds the file open (`lsof`) | turn open / closed + pid in `active_sessions.json` |
| Needs you | job `blocked`, session `waiting` | see below | see below |
| Where it works | recorded worktree, live cwd | cwd + paths its tool calls touch | cwd + paths its tool calls touch |
| PRs | job `children` | links in its messages | links in its messages |

Codex and Grok sessions are listed while open and for 7 days after their last
activity. Sub-agent threads are folded into the session that spawned them.

A thread you **named in the Codex TUI** is treated as one of your agents for those
7 days even when no process holds its file: Codex's app-server unloads inactive
threads but still lists them in its Command Center. It shows as `idle` (or
`needs you` if it ended on a question), not `done`.

## Stages

**Agent stage** (the Jobs table): `needs you`, `working`, `idle`, `failed`, `done`,
`stopped`, `no agent` (a worktree with nobody on it).

**Needs you** means the agent can't continue without you. Claude Code records that
itself. Codex and Grok don't, so for an *open* session it is inferred from:

- an approval or permission prompt nobody has answered;
- a final message that asks you something (`jobs::question_in`: a trailing `?`, or
  "let me know", "should I", "want me to", …);
- a turn that ended in an error or was interrupted;
- model calls that gave up (Grok: spending or rate limit, `retry_state`);
- a Grok goal that paused itself (not one you paused).

A closed session is never `needs you`: there's nobody to answer. (A named Codex
thread isn't closed in this sense; see above.)

**Worktree stage** (the Worktrees table): `needs you`, `working`, `review` (an agent
finished and left unmerged work), `parked` (unmerged, no agent, recently touched),
`stale` (unmerged, no agent, untouched for `stale_days`), `merged` (everything is
already in `origin/main`, including squash- and rebase-merges; found with
`git merge-tree`), `empty`.

## Which worktree is an agent in?

In order of trust:

1. the worktree it recorded (Claude Code);
2. the directory its live process is in;
3. the worktree most of its **recent tool calls** work in. Codex and Grok sessions
   stay rooted where they started even after the agent creates a worktree and
   works there, so file arguments, absolute paths and `cd` targets are resolved to
   git checkouts and the most recent work wins. Build output and caches
   (`target`, `node_modules`, …) don't count;
4. the directory its transcript was written from;
5. an unambiguous name match (Claude background agents only).

An agent working in a checkout outside this repo is shown as `↗ <folder>`. Besides
the repo's worktrees, the Worktrees table has a `main` row while an agent is working
in the main checkout, and a `↗` row for each outside checkout, so every agent at work
appears somewhere.

**Created in** (Worktrees) comes from where each tool puts its worktrees —
`.claude/worktrees/`, `~/.codex/worktrees/`, `~/.grok/worktrees/`,
`~/.cursor/worktrees/` — or, elsewhere, the tool of the first agent that worked in it.

## Adding another coding agent

1. Add a variant to `Tool` in `src/collect/jobs.rs` (with its label), and a badge
   glyph and colour in `src/theme.rs` (`tool_badge`, `created_in`).
2. Write `src/collect/<tool>.rs` returning `Vec<Job>`. Fill in what you can: `name`,
   `state` (`working` / `blocked` / `idle` / `done` / `failed` / `stopped`), `model`,
   `detail` (what it's doing), `needs` (what it wants from you), `cwd`,
   `live_cwd`, `created_at` / `updated_at`, `prs`, `tokens`, `transcript`, and
   `touched` (checkout roots from its tool calls, via `util::checkouts_of`). Keep it
   cheap: read incrementally (see `codex.rs`'s per-file offsets) and cache by file
   length.
3. Add a `[agents]` toggle (`config.rs`, `settings.rs`, `app.rs`, `render/settings.rs`)
   and call the collector from `refresh::gather_agents`.
4. If it has a conversation log, add a drill-in timeline (see `read_timeline` in
   `codex.rs` and the match in `render/dashboard.rs`).
5. Add tests with fixture lines from a real session (see the tests at the bottom
   of `codex.rs` and `grok.rs`), and add the tool to `src/demo.rs`.
6. Document it in the README's "Supported agents" table and `CHANGELOG.md`.

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/logo.png" alt="code-cockpit" width="320">
</p>

<h1 align="center">code-cockpit</h1>

<p align="center">
  A live, read-only terminal dashboard for your coding agents — <strong>Claude Code</strong>, <strong>OpenAI Codex</strong> and <strong>Grok Build</strong> side by side —
  and the dev environment they work in: git worktrees, which agent is on each and what stage it's at, token/USD cost, rate-limit proximity, Docker, dev endpoints, code stats, and tool &amp; skill usage in one responsive TUI.
</p>

<p align="center">
  <a href="https://github.com/shaunbarney/code-cockpit/actions/workflows/ci.yml"><img src="https://github.com/shaunbarney/code-cockpit/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://crates.io/crates/code-cockpit"><img src="https://img.shields.io/crates/v/code-cockpit?logo=rust&color=2e5ee8" alt="crates.io"></a>
  <a href="https://docs.rs/code-cockpit"><img src="https://img.shields.io/docsrs/code-cockpit?logo=docsdotrs" alt="docs.rs"></a>
  <a href="LICENSE"><img src="https://img.shields.io/crates/l/code-cockpit?color=blue" alt="License: MIT"></a>
</p>

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-overview.png" alt="The Overview: every agent, worktree, branch and open pull request in one table, grouped into needs you, ready to merge, working, PR open and finished" width="100%">
</p>

<p align="center"><sub>Try it without any agents running: <code>code-cockpit --demo</code> (the data above is invented).</sub></p>

---

`code-cockpit` is a single, fast Rust TUI that answers "what's going on?" when you have many coding agents working at once: which worktrees are live, which agent — Claude Code, Codex or Grok Build — is on each, which tool created each worktree, what model it's using, what it's doing, and whether it's waiting on you. It reads only local files (`~/.claude/…`, `~/.codex/…`, `~/.grok/…` and files in your repo) and standard CLIs (`git`, `docker`, `lsof`, `claude`) — no network required for the core, no daemon, no telemetry.

> **Formerly `claude-cockpit`.** It was renamed once it stopped being Claude-only. Existing `claude-cockpit.toml` / `~/.config/claude-cockpit/config.toml` files are still read, as fallbacks after the new `code-cockpit` names.

It has two views. Switch between them with `s` (the first row of settings).

## The Overview

One table that answers "what's at what stage, with which agent?" without cross-referencing anything. Every agent gets its own row (even when several share a worktree), so does every worktree nobody is on, and every open PR that isn't checked out.

Each row shows the **agent**, its **stage**, the **worktree**, **branch**, **PR**, which tool **created** the worktree, the **model**, uncommitted and unmerged **changes** (`↑` commits ahead, `~` files uncommitted), and when it was last **active**. Rows are grouped by what they need from you:

| Group | What's in it |
|-------|--------------|
| **Needs you** | An agent is waiting on your answer or approval. Longest wait first. |
| **Ready to merge** | An open PR with passing checks and no conflicts. |
| **Working** | Agents busy now, listed by name so rows don't jump around. |
| **PR open, not ready** | Checks running or failing, conflicts, review outstanding, or unpushed work. |
| **To review** | An agent stopped and left unmerged work behind. |
| **Unattended** | Unmerged work with nobody on it. |
| **Finished** | Done or merged. |

`Enter` opens the row's agent, `w` opens its worktree (files, diffs, commits), and `/` searches everything — `/needs`, `/ready`, `/codex`, a branch name, a PR number. A grey PR number with no status is one the agent linked that's no longer open on that branch.

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-search.png" alt="Searching the Overview for codex: matches are highlighted and the search prompt sits at the bottom" width="100%">
</p>

It fits narrow terminals too. `Created in` shrinks to the tool's badge, and `Model` and `Changes` make way:

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-overview-compact.png" alt="The Overview in a narrow terminal, still showing agent, stage, worktree, branch, PR, creator and last activity" width="75%">
</p>

## Separate widgets

The other view is a grid of the widgets you choose. Jobs and Worktrees side by side, for example, with what each agent is doing:

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-dashboard.png" alt="The Jobs and Worktrees widgets: agents with their model and current activity, and worktrees with stage, PR, agent, creator, branch and churn" width="100%">
</p>

Each agent carries its tool's badge — <code>✻</code> Claude Code, <code>◎</code> Codex, <code>✕</code> Grok Build — and its stage: yellow **needs you**, green **working**, grey **done**. On a narrower terminal, columns drop out in order of importance:

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-compact.png" alt="The widget grid in a narrower terminal" width="70%">
</p>

## Drill into a worktree

Open any worktree to see who's on it, whether it would merge cleanly, its changed files and recent commits. `Enter` on a file shows the diff.

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-worktree.png" alt="A worktree detail view: the agent on it, a merge-readiness verdict, changed files and recent commits" width="80%">
</p>

## Widgets

| Widget | What it shows |
|--------|---------------|
| **Worktrees** | Every git worktree with the **stage** it's at — `needs you` · `working` · `review` · `parked` · `stale` · `merged` · `empty` — the **agent** on it, which tool it was **created in** (Claude Code, Codex, Grok Build, Cursor), its branch, ahead/dirty counts and churn, and when anything last happened there (commit, uncommitted edit, or agent heartbeat). Sorted so what needs you is on top and dead worktrees sink to the bottom. Drill in for the owning agent, changed files, an in-app diff, recent commits, and a merge-readiness verdict. |
| **Jobs** | Every coding agent in one list — Claude Code background agents and interactive sessions, OpenAI Codex sessions, and Grok Build sessions — with its stage, the **model** it's on (`opus 5.5`, `gpt-6-astra`, `grok-4.7`, …), the worktree it's in, what it's doing right now (or what it **needs from you**), its PRs, when it started and when it was last active. Agents that need you sort first. Drill in for the agent's event timeline (Claude's `timeline.jsonl`, or the Codex / Grok conversation). |
| **Cost** | Total / today / per-model token totals and **USD cost** from your transcripts (deduped by `message.id`), with a braille spend-trend and cache-hit %. Drill in for a per-day and per-model breakdown. |
| **Rate** | Rate-limit proximity: a rolling **5-hour prompt** gauge (the unit the Claude Code subscription limit actually uses) vs your plan cap, an **OTPM** output-tokens-per-minute burn gauge, a reset countdown, and a token-rate sparkline. Set `plan` in config for a true %; otherwise it auto-scales to your busiest observed window. |
| **Code** | Total lines by language (code + comments + blanks, à la `wc -l`; via `tokei`), counted over **git-tracked files only** (`git ls-files`) — so gitignored paths, build output, and sibling worktrees don't inflate it. Per-language icons, colours, and a size bar. |
| **Docker** | Containers with health, CPU/mem, ports. Drill in for recent logs. |
| **Ports** | Dev-endpoint health (up/down, latency, owning PID). Auto-discovers ports from your `docker-compose` / `Dockerfile` files, plus anything in config; falls back to live TCP listeners. |
| **Tools** | Most-used tools across your recent sessions (Bash, Edit, Read, Grep, MCP tools…) over the last 7 days, with usage counts and bars — parsed from `tool_use` blocks in the transcripts. |
| **Skills** | Your Claude Code skills — personal (`~/.claude/skills`), project, and plugin — ranked by how often you've actually invoked them, with source tag and a usage bar. Drill into a skill for its source, path, usage, and full description. |

### Worktree stages

The Worktrees widget answers "is anything still happening here, or is this dead?" by combining git state with the agents attached to each worktree:

| Stage | Meaning |
|-------|---------|
| `needs you` | An agent on this worktree is blocked on you — a question, a permission prompt, a decision. |
| `working` | An agent is actively working here. |
| `review` | An agent finished (or is sitting idle) and left unmerged work behind — your move. |
| `parked` | Unmerged work with no agent on it, touched recently. |
| `stale` | Unmerged work with no live agent, untouched for `stale_days` (default 3). Probably dead — go look. |
| `merged` | Nothing uncommitted, and everything on the branch is already in `origin/main` (or `main`). This catches squash- and rebase-merges, whose commits still count as "ahead". Safe to remove. |
| `empty` | No commits and no changes. |

An agent is matched to its worktree by, in order: the worktree it recorded, the directory its live process is in (for Codex, the directory of its latest turn), the worktree most of its recent file reads, edits and `cd`s land in (Codex and Grok sessions stay rooted where they started even after the agent creates a worktree and works there), the directory its transcript was written from, and finally an unambiguous name match. An agent whose recent work is in a checkout outside this repo shows that checkout as `↗ <folder>`. Paths in build-output and cache folders (`target`, `node_modules`, `.venv`, …) don't count.

Every agent at work shows up in Worktrees: besides the repo's worktrees there is a `main` row while an agent is working in the main checkout, and a `↗ <folder>` row for each outside checkout an agent is working in.

### Open pull requests

When a worktree's branch has an open PR, a **PR** column tells you whether it's finished and waiting to be merged. The Worktrees title counts the ones that are.

| PR shows | Meaning |
|----------|---------|
| `#57 ready` | Checks passed, no conflicts, nothing outstanding — **merge it**. |
| `#57 checks` | CI is still running. |
| `#57 failing` | A check failed. |
| `#57 conflicts` | It conflicts with the base branch. |
| `#57 changes` | A reviewer asked for changes. |
| `#57 review` | A required review hasn't happened yet. |
| `#57 draft` | Still marked as a draft. |
| `#57 unpushed` | The worktree has commits or edits the PR doesn't include, so it isn't finished. |

This needs the [GitHub CLI](https://cli.github.com) (`gh`), signed in. It asks GitHub once a minute and only reads. Without `gh` the column simply doesn't appear; set `pull_requests = false` under `[worktrees]` to switch it off. Try `/ready` to jump between the PRs you can merge.

### Supported agents

| Agent | Where it's read from | Stages |
|-------|----------------------|--------|
| **Claude Code** — background (`claude --bg`) | `~/.claude/jobs/*/state.json`, live status from `claude agents --json` | needs you · working · done · failed · stopped |
| **Claude Code** — interactive | `claude agents --json` (sessions inside this repo) | needs you · working · idle |
| **OpenAI Codex CLI** | `~/.codex/sessions/**/rollout-*.jsonl` (or `$CODEX_HOME`), thread names from `session_index.jsonl`, open sessions via `lsof` | needs you · working · idle (open, between turns) · done · stopped (killed mid-turn) |
| **Grok Build** (xAI; Cursor's agent since the Nov 2026 rename: the `grok` / `agent` CLI) | `~/.grok/sessions/<cwd>/<id>/` (or `$GROK_HOME`): `summary.json` for title, model and last-turn summary, `events.jsonl` for turns and permission prompts, `updates.jsonl` for what it's doing; open sessions from `active_sessions.json` | needs you (unanswered permission) · working · idle · done · failed · stopped |

**Needs you works the same for every tool.** Claude Code records it itself (a blocked job, a session waiting on a prompt). Codex and Grok don't, so an open session is flagged `needs you` when it is waiting on an approval or permission prompt, its last turn ended on a question to you ("Should I…?", "Let me know…"), its turn died (error, interrupted), its model calls gave up (spending or rate limit), or a Grok goal paused itself. The Doing column says which.

Codex and Grok sessions are listed while open, and for 7 days after their last activity. Their sub-agent threads are folded into the session that spawned them, and Grok tabs that were opened but never used are skipped. Turn either off with `codex = false` / `grok = false` under `[agents]`, or from the settings panel.

The Worktrees **Created in** column comes from where each tool puts its worktrees (`.claude/worktrees/`, `~/.codex/worktrees/`, `~/.grok/worktrees/`, `~/.cursor/worktrees/`) or, for a worktree somewhere else, the tool of the first agent that worked in it. `—` means it was made by hand.

## Install

With Rust 1.88 or newer (`rustup`):

```bash
# from crates.io (after the first published release)
cargo install code-cockpit

# straight from git (works today)
cargo install --git https://github.com/shaunbarney/code-cockpit

# or from a local clone
git clone https://github.com/shaunbarney/code-cockpit
cd code-cockpit
cargo install --path .
```

Then, from inside any git repository:

```bash
code-cockpit
```

## Usage

```
code-cockpit                 # launch the interactive cockpit (default)
code-cockpit --tui           # force the interactive cockpit explicitly
code-cockpit --worktrees     # one-shot: print the worktrees table and exit
code-cockpit --code          # one-shot: worktrees + repo lines, stacked
code-cockpit --watch         # one-shot render, refreshed in place
code-cockpit --watch --interval 5   # …refreshing every 5s (default 10)
code-cockpit --demo          # explore on built-in demo data (nothing read from your machine)
code-cockpit --help
```

### Keys

Controls are vim-style, and the arrow keys work too.

| Key | Action |
|-----|--------|
| `j` `k` / `↓` `↑` | Move down / up a row, crossing into the next widget at the edge; scroll inside a detail view |
| `h` `l` / `←` `→` | Move focus between widgets; inside a detail view, back / open |
| `gg` / `G` | Jump to the top / bottom (`Home` / `End`) |
| `Ctrl-d` / `Ctrl-u` | Half a page down / up (`PageDown` / `PageUp`, `Ctrl-f` / `Ctrl-b`) |
| `/` | **Search** |
| `n` / `N` | Next / previous match |
| `Enter` / click | Drill into the focused row/widget (worktree · job · container · cost · ports · repo) |
| `Esc` | Clear the search, back out of a view, close help |
| `Tab` | Cycle focus |
| `w` | In the Overview, open the row's worktree |
| `e` | Expand the focused widget to full screen |
| `s` / `,` | Open **settings** — choose which widgets show, their order, and what Jobs/Worktrees list |
| `r` | Refresh now |
| `?` | Toggle the help overlay |
| `q` / `Ctrl-C` | Quit |

The mouse works too — click a widget to focus it, click a row to select it, and scroll to move the selection or a diff.

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-help.png" alt="The in-app key help" width="65%">
</p>

### Search

Press `/` and start typing. The cursor jumps to the first match as you type and every match is highlighted.

- `Enter` keeps the search, then `n` / `N` walk the matches; `Enter` again opens the one you're on.
- `Esc` cancels and puts the cursor back where it was.
- While typing, `↑` `↓` step through matches, `Ctrl-w` deletes a word and `Ctrl-u` clears.
- Lowercase queries ignore case; add a capital to make it case-sensitive.

On the dashboard it searches every table at once — agent name, stage, model, tool, worktree, branch, PR (`#212`) or what the agent is doing — so `/needs` takes you to whoever is waiting on you, and `/grok` to your Grok sessions. Inside a job timeline, diff, container log or a worktree's file list, it searches that view.

## Settings

Press `s` to open the settings panel. Every change applies immediately and is saved to your config file (the one that was loaded, else `~/.config/code-cockpit/config.toml`), leaving the rest of the file — comments included — untouched.

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-settings.png" alt="The settings panel: switch between the single overview and separate widgets, choose widgets, and pick which agents are listed" width="90%">
</p>

- **View** — the single overview, or separate widgets.
- **Widgets** — `space` shows or hides a widget; `J` / `K` move it down / up. The order is the on-screen order and the `Tab` order. One or two widgets stack full-width; three or four form a 2-wide grid. Hidden widgets cost nothing: their collectors don't run (no `docker`, `tokei`, port probes, or transcript scans for widgets you've switched off).
- **Agents** — limit Jobs to this repo's agents, include or drop interactive Claude sessions, Codex sessions and Grok sessions, add a `no agent` row for each unowned worktree, and auto-hide finished agents after a while.
- **Worktrees** — how many days of silence make unattended work `stale`.

A focused "which agent is on which worktree" dashboard is just:

```toml
view = "overview"            # everything in one table
# …or a grid of widgets:
# widgets = ["jobs", "worktrees"]
```

## Configuration

`code-cockpit` works with zero config. The **Ports** widget populates itself in this order:

1. Any explicit `[[endpoints]]` from your config.
2. **Auto-discovered docker ports** — it scans the repo (bounded depth, skipping `node_modules`/`target`/`vendor`/…) for `docker-compose.yml` / `compose.yaml` (published host ports, short *and* long syntax) and `Dockerfile`s (`EXPOSE`), labelling each by its service or directory.
3. If both are empty, live local TCP listeners via `lsof`.

To pin endpoints, set rate-limit caps, or turn docker discovery off, drop a `code-cockpit.toml` in the repo root, or `~/.config/code-cockpit/config.toml`:

```toml
# Widgets to show, in display + Tab order. Omit to show them all.
# Names: worktrees, jobs, cost, rate, code, docker, ports, tools, skills.
widgets = ["jobs", "worktrees"]

[agents]
repo_only           = false  # hide background agents that belong to other repos
interactive         = true   # also list interactive Claude sessions open in this repo
codex               = true   # also list OpenAI Codex sessions
grok                = true   # also list Grok Build sessions
orphan_rows         = true   # add a "no agent" Jobs row for each unowned worktree
hide_finished_hours = 0      # drop finished agents after N hours (0 = never)

[worktrees]
stale_days = 3               # unattended, unmerged work is "stale" after N days
pull_requests = true         # show each branch's open PR (needs the `gh` CLI)
```

```toml
# Auto-discover endpoints from docker-compose / Dockerfile port mappings
# in the repo, in addition to any [[endpoints]] below. Default: true.
discover_endpoints = true

# Dev endpoints to health-check in the Ports widget.
[[endpoints]]
label = "frontend"
port  = 3000

[[endpoints]]
label = "backend"
host  = "127.0.0.1"   # optional, defaults to 127.0.0.1
port  = 8080

# Rate widget caps. The Claude Code subscription limit is measured in PROMPTS
# per rolling 5h, so set your `plan` for a true gauge (the plan can't be
# detected locally — run `/status` in Claude Code if unsure). Anything omitted
# auto-scales to your own busiest observed window.
[rate_limit]
plan           = "max5x"   # pro | max5x | max20x  → 5h prompt cap (~20/100/400)
# prompts_5h   = 100       # explicit prompt cap (overrides `plan`)
output_per_min = 100000    # output tokens/min (OTPM) — the tightest API limit
```

See [`code-cockpit.toml.example`](code-cockpit.toml.example).

## Data sources

Everything is read locally and best-effort — a missing tool or file just yields an empty widget, never a crash:

- **Jobs** — `~/.claude/jobs/*/state.json`, `~/.claude/jobs/*/timeline.jsonl`, plus `claude agents --json` (the CLI's documented session listing) for live process status and interactive sessions; each agent's model comes from the newest assistant message in its session transcript (`~/.claude/projects/…/<session>.jsonl`, tail only). Codex sessions come from their rollout files in `~/.codex/sessions` (read incrementally — only new bytes after the first pass), with `lsof -c codex` telling open sessions from closed ones. Grok Build sessions come from `~/.grok/sessions` and `~/.grok/active_sessions.json`
- **Cost** — `~/.claude/projects/**/*.jsonl` (incrementally scanned, cached by mtime). Prices are a vendored Claude table, refreshed from [LiteLLM](https://github.com/BerriAI/litellm) when online and cached to `~/.claude/.cockpit-prices.json`.
- **Rate** — output-token usage from those same transcripts (OTPM) + prompt timestamps from `~/.claude/history.jsonl` (the rolling 5-hour prompt window)
- **Code** — [`tokei`](https://github.com/XAMPPRocky/tokei) over `git ls-files` (git-tracked files only)
- **Git / Worktrees** — `git` CLI in the current repo
- **Docker** — `docker ps` / `docker stats` / `docker logs`
- **Ports** — `docker-compose`/`Dockerfile` port mappings in the repo, then `lsof` + TCP connect
- **Tools** — `tool_use` blocks in `~/.claude/projects/**/*.jsonl` (deduped by `message.id`)
- **Skills** — `SKILL.md` files in `~/.claude/skills`, `<repo>/.claude/skills`, and `~/.claude/plugins/**/skills`; usage from `Skill` tool-use blocks in the transcripts

> **v1 is read-only.** The cockpit inspects; it never kills an agent, stops a container, or touches your branches.

## Documentation

The full docs are in [`docs/`](docs/README.md): [configuration](docs/CONFIGURATION.md), [how each agent is read](docs/AGENTS.md) (stages, "needs you", worktree matching, adding another tool), [architecture](docs/ARCHITECTURE.md), [development](docs/DEVELOPMENT.md) and [releasing](docs/RELEASING.md). Changes are listed in the [changelog](CHANGELOG.md).

## Building from source

```bash
cargo build --release    # binary at target/release/code-cockpit
cargo test               # unit + headless render tests
cargo clippy
```

## Contributing

Contributions are welcome: bug reports, support for another coding agent, and layout fixes especially. Read [CONTRIBUTING.md](CONTRIBUTING.md) first (it's short), and please follow the [code of conduct](CODE_OF_CONDUCT.md). The one rule that shapes everything: the cockpit is **read-only**, so it never kills, stops or changes anything it shows.

To report a security problem, see [SECURITY.md](SECURITY.md); please don't open a public issue for it.

## Acknowledgements

Built on [`ratatui`](https://ratatui.rs). LOC counting by [`tokei`](https://github.com/XAMPPRocky/tokei); pricing data from [LiteLLM](https://github.com/BerriAI/litellm).

## License

MIT — see [LICENSE](LICENSE).

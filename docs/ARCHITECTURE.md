# Architecture

`code-cockpit` is one Rust binary (plus a library crate so docs.rs can build it).
It reads local files and standard CLIs, never writes to anything it observes, and
keeps the UI thread free of IO.

## Two render stacks

| | Interactive TUI | One-shot CLI |
|---|---|---|
| Flags | none, `--tui`, `--demo` | `--worktrees`, `--code`, `--watch` |
| Code | `event.rs` → `render/dashboard.rs` → `render/widgets/*`, `render/detail/*` | `render.rs` |
| Built on | ratatui `Frame`s, styled from `theme.rs` | `comfy-table` + `console` strings |

They don't share rendering code: changing a column or colour in one doesn't affect
the other.

## Threads and data flow

The UI thread owns `App` and runs the event loop (250 ms poll). It redraws only
when `DashboardData.rev` changes or input arrives, so an idle dashboard does no
rendering. `refresh::spawn` starts three background threads that gather data and
publish into a shared `Arc<Mutex<DashboardData>>`:

| Thread | Cadence | Does |
|---|---|---|
| slow | 10 s (`git fetch` every ~60 s) | worktrees, open PRs (`gh`, cached 60 s), lines of code, agents, docker, endpoints |
| fast | 2 s | re-reads agents and re-joins them to the last worktrees; every 3rd tick asks `claude agents --json` for live sessions |
| cost | 10 s | usage + tool-use + skill scans, price refresh |

Each tick re-checks which widgets are enabled, so collectors for hidden widgets are
skipped. The rule for locks: **hold the mutex as briefly as possible and never
render while holding it** — the renderer clones the slices it needs, drops the
guard, then draws.

```
collect::*  ─►  refresh::publish_*  ─►  Arc<Mutex<DashboardData>>  ─►  render (clone, unlock, draw)
(IO, per tool)   (swaps its own slice,      (rev bumped on every publish)
                  bumps rev)
```

## The agent ↔ worktree join

`collect/link.rs` is a pure function, `link(jobs, live, worktrees, cfg, now)`, so
every classification rule is unit-tested without IO. Jobs and worktrees are
published together so the two tables never disagree within a frame. The fast thread
re-joins against the last-published worktrees, which is why `link` first drops any
rows it added on an earlier pass (the `main` and `↗` rows). See
[AGENTS.md](AGENTS.md) for the rules.

## The Overview

`collect/overview.rs` merges agents, worktrees and open PRs into one list, and
decides which group each row belongs to. It's pure, like `link`, and runs at draw
time from the published data. Nothing may be dropped: each agent, each unclaimed
worktree and each uncovered open PR produces exactly one row.

## UI state

`View` is `Dashboard | Expanded(widget) | Detail(detail)`. `App::back()` pops
`Diff → Worktree → Dashboard`. Input is a pure `map_key(code, mods) -> Action`
followed by `apply(app, action)`. `handle_key` sits in front of it and hands the
key to the settings panel or the `/` prompt when one is open, and holds the first
`g` of `gg`.

Search (`search.rs`) matches on each row's underlying data rather than the screen,
so text cut off by a narrow column is still found. Highlighting is a pass over the
rendered buffer after the view is drawn, so no widget needs to know about it.

The mouse uses a per-frame hit map
(`FrameRects`) written by the renderer.

The settings panel (`settings.rs`, `render/settings.rs`) is a modal that owns the
keyboard and mouse while open. It mutates the shared `Arc<Mutex<Config>>` (which the
refresh threads read each tick) and saves with `toml_edit`, so comments survive.

## Layout

`layout.rs` maps the terminal size to a `Band` (TooSmall / Compact / Medium / Wide),
which decides how many of your enabled widgets fit and how many columns to use.
Stacked tables are sized by their row counts (`place_stacked`), and a `↓ N more`
marker shows when rows are cut off. Each table widget chooses its columns from its
own width (e.g. the Jobs table drops PR, then Model, as it narrows).

## Where each widget gets its data

All local and best-effort: a missing tool or file just means an empty widget.

| Widget | Source |
|--------|--------|
| Jobs, Overview | Agent session files and CLIs; see [AGENTS.md](AGENTS.md) |
| Worktrees | `git` in the current repo; open PRs from `gh pr list` |
| Cost | `~/.claude/projects/**/*.jsonl`, scanned incrementally; a vendored price table, refreshed from LiteLLM |
| Rate | Output tokens from those transcripts; prompt times from `~/.claude/history.jsonl` |
| Code | `tokei` over `git ls-files` (tracked files only) |
| Docker | `docker ps`, `docker stats`, `docker logs` |
| Ports | Config, then `docker-compose` / `Dockerfile` ports, then `lsof`, each with a TCP check |
| Tools | `tool_use` blocks in the transcripts, deduplicated by message id |
| Skills | `SKILL.md` files in `~/.claude/skills`, the repo and plugins; use counted from transcripts |

## Conventions that matter

- **Colours live in `theme.rs`.** Widgets take a `&Theme`; never hardcode a colour.
- **Cost correctness.** Assistant messages are logged repeatedly while streaming;
  `collect/usage.rs` dedupes by `message.id`. Removing that roughly doubles cost.
- **Best-effort everywhere.** A missing file or tool means an empty widget.
- **Read-only.** Nothing here may kill, stop, delete or write outside the config
  file and the price cache.
- **The one-frame `table_offset` lag** (the "Fix-7" comment in `dashboard.rs`) is
  deliberate: clicks resolve against the previous frame's scroll offset and
  self-correct.

## Module map

```
src/
  main.rs, lib.rs        CLI entry, library root
  app.rs                 App, DashboardData, View, settings state
  event.rs               run loop, key/mouse routing
  search.rs              the vim-style `/` search
  collect/overview.rs    agents + worktrees + PRs as one grouped list
  refresh.rs             background threads, publish_*, gather_agents
  config.rs, settings.rs config load/save, settings logic
  layout.rs, widget.rs   size bands and grid placement, widget identity
  theme.rs, util.rs      colours; formatting and path helpers
  demo.rs                built-in demo data and HTML snapshots
  collect/               one collector per data source (git, jobs, codex, grok, ...)
  render/                dashboard, widgets/*, detail/*, settings popup
  render.rs              the one-shot CLI renderer
```

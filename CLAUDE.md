# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

`code-cockpit` (formerly `claude-cockpit`) is a single-binary Rust TUI dashboard that surfaces git worktrees, coding agents (Claude Code background + interactive sessions, OpenAI Codex sessions, and Grok Build sessions) in one Jobs list, token/USD cost, rate-limit proximity, Docker, dev endpoints, and tool usage. It reads only local files (`~/.claude/…`, `~/.codex/sessions`, `~/.grok/sessions`, plus repo `docker-compose`/`Dockerfile`s for endpoint discovery) and standard CLIs (`git`, `docker`, `lsof`, and `claude agents --json` for live session status) — no daemon; network only via `git fetch`, `gh pr list` and the price refresh; **read-only** (it never kills a job, stops a container, or touches branches). Every data source is best-effort: a missing tool or file yields an empty widget, never a crash.

## Commands

```bash
cargo build                       # debug build
cargo build --release             # release binary at target/release/code-cockpit (lto, opt-level 3)
cargo run                         # launch the interactive TUI (must be inside a git repo)
cargo run -- --worktrees          # one-shot: worktrees table; also --code, --watch, --interval N

cargo test                        # all unit + headless render tests (~150, colocated #[cfg(test)] mods)
cargo test focus_cycles_all       # single test by name
cargo test layout::tests          # a single module's tests

cargo clippy                      # lint (CI-relevant; keep clean)
cargo fmt                         # rustfmt
```

The TUI reads the **current working directory's** git repo, so run/test it from inside a repo with worktrees to see real data.

## Architecture

### Two separate render stacks — don't conflate them
- **Interactive TUI**: `event.rs` (run loop) → `render/dashboard.rs` (grid composition) → `render/widgets/*` + `render/detail/*`. Built on **ratatui** `Frame`s, styled via `theme.rs`.
- **One-shot CLI** (`--worktrees`/`--code`/`--watch`): `render.rs` (top level) builds **strings** with **comfy-table** + **console**, colored with the `VIOLET` const. This path never touches ratatui or `App`.

Adding a column or color to one path does **not** affect the other.

### Threading & data flow
The UI thread owns `App` and runs `event_loop` (250 ms poll). It **redraws only when `DashboardData.rev` changes or input arrives** — every `publish_*` bumps `rev`, so an idle dashboard does no rendering work (background refreshes bump `rev` every 2–10 s, which keeps ages/countdowns ticking). `refresh::spawn` starts three background threads that gather collectors off the UI thread and publish into a shared `Arc<Mutex<DashboardData>>`:
- **slow (10 s)**: `gather_all` — worktrees, LOC, jobs, activity, docker, endpoints. `git fetch` is throttled to every 6th tick (~60 s), not every 10 s. Open PRs come from `gh pr list` (`collect/prs.rs`, cached 60 s, `[worktrees] pull_requests`).
- **fast (2 s)**: jobs only — the one widget that benefits from a tight cadence (live agent state). Every 3rd tick it also runs `claude agents --json` (`collect/agents.rs`) for live process status + interactive sessions. Each agent's model is read from the tail of its session transcript (`collect/model.rs`, cached, re-read at most every 10 s) because neither `state.json` nor the CLI reports it. Endpoint discovery stays on the slow thread (it walks the repo for docker files).
- **cost (10 s)**: usage scan (also computes `RateStats` for the Rate widget) + tool-use scan (Tools widget) + skill scan (Skills widget — `~/.claude/skills`/plugins + project, with usage from `Skill` tool-use blocks); refreshes LiteLLM prices once, the first time Cost or Rate is enabled.

Collectors for widgets the user has hidden are **skipped** — each thread checks `Config::enabled_widgets()` every tick (see `gather_all`), so don't assume a `DashboardData` slice is populated.

### Agent sources
`refresh::gather_agents` merges every tool's agents into one `Vec<Job>` before `link()`: Claude Code background jobs (`collect/jobs.rs`), Codex sessions (`collect/codex.rs`, gated on `[agents] codex`), Grok Build sessions (`collect/grok.rs`, gated on `[agents] grok`; open sessions from `~/.grok/active_sessions.json`), and — inside `link()` — interactive Claude sessions from `claude agents --json`. `Job::tool` says which tool a row came from; everything downstream (stages, worktree attribution, widgets) is tool-agnostic. Codex rollouts are folded **incrementally** (a per-file byte offset; only appended bytes are read after the first pass) and open sessions come from `lsof -c codex`. `Worktree::created_in` (the Worktrees "Created in" column) is set in `link()` from the tool's worktree directory, falling back to the earliest agent's `Tool`. To add another agent tool, write a collector that yields `Job`s with its own `Tool` variant and extend `gather_agents`.

Config is read from `code-cockpit.toml` / `~/.config/code-cockpit/config.toml`, with the pre-rename `claude-cockpit` paths as fallbacks (`config::candidate_paths`) — keep those fallbacks.

### Agents ↔ worktrees (`collect/link.rs`)
Jobs and Worktrees are published **together** by `publish_linked` after the pure `link()` join: it overlays live session status, attributes each agent to a worktree (recorded path → live cwd → transcript dir → unambiguous name), computes each worktree's `Stage` (`needs you`/`working`/`review`/`parked`/`stale`/`merged`/`empty`), and sorts both lists. All classification rules live there and are unit-tested without IO — change behaviour in `link.rs`, not in the widgets. `Worktree::landed` (merged detection via `git merge-tree`) is computed in `collect/git.rs`.

### The Overview (`collect/overview.rs` + `render/widgets/overview.rs`)
`view = "overview"` makes `Config::enabled_widgets()` return just `WidgetKind::Overview` (which is not in `WidgetKind::all()`); the user's `widgets` list is untouched. `overview::build(jobs, worktrees, open_prs)` is pure: one `Item` per agent, per unclaimed worktree and per open PR with no checkout, each in a `Lane`. Grouping rules live there. The widget draws lines itself (group headings and spacers sit between rows), so mouse clicks go through `App::overview_hits`, not `row_at`.

### Settings (`settings.rs` + `render/settings.rs`)
`s` opens a modal panel that owns the keyboard/mouse while open. `settings::apply` mutates the shared `Arc<Mutex<Config>>` (read by the refresh threads), saves via `config::save_settings` (toml_edit — preserves the user's comments and unrelated keys), and `App::sync_visible` re-derives the widget list. `App::new` has no `cfg_path`, so tests never write a config file.

Flow: `collect::*` (IO-bound domain snapshot) → `refresh::publish_<x>` swaps **only its own slice** of `DashboardData` and bumps `rev` → `render::dashboard::render` **clones the slices out of the mutex, drops the guard, then renders**. Hold the lock as briefly as possible; never render while holding it. The manual `r` refresh (which calls `refresh_now`, i.e. `git fetch` + `gather_all`) is debounced with the `REFRESH_INFLIGHT` atomic.

### UI state machine (`app.rs`)
`View` = `Dashboard | Expanded(WidgetKind) | Detail(Detail)`, where `Detail` = `Worktree | Job(idx) | Container(idx) | Diff`. `App::back()` pops `Diff → Worktree → Dashboard`. Worktree detail is special: it keys off `last_wt_idx`/`wt_detail` rather than carrying an index, because drilling into a file diff needs the cached `WorktreeDetail`.

### Input (`event.rs`)
`handle_key` gives the key to the settings panel or the `/` search prompt (`search.rs`) if open; otherwise pure `map_key(code, mods) -> Action`, then `apply(app, action, root)` mutates `App`. Controls are vim-style (`j`/`k` equal the arrows, `gg`/`G`, `Ctrl-d`/`Ctrl-u`, `n`/`N`). Mouse routing uses `FrameRects` (the per-frame hit map written by `dashboard.rs` each draw) to find the clicked widget/row. Note the intentional one-frame lag in `table_offset` (see the "Fix-7" comment in `dashboard.rs`) — clicks resolve against the previous frame's scroll offset and self-correct; do not "fix" it.

### Widget identity (`widget.rs`)
`WidgetKind` is the focus/identity backbone. `WidgetKind::all()` is the *default* order; the user's `widgets = [...]` config (`App::visible`) decides which widgets show and in what order, and the size band trims that list (3 / 6 / all). `key()`/`from_key()` are the config slugs. `layout.rs` maps a `Rect` → `Band` (TooSmall/Compact/Medium/Wide) → widget set + column count → `place()` grid.

## Conventions

- **Colors live in `theme.rs`** for the TUI (widgets take a `&Theme`, never hardcode) and in `render.rs`'s `VIOLET`/comfy-table cells for the one-shot path. Keep those two in mind as the only color sources.
- **Cost correctness**: assistant messages are logged repeatedly while streaming — `collect/usage.rs` **dedupes by `message.id`** or cost roughly doubles. Don't remove that. Pricing is vendored (per-million → per-token) with cache-write=1.25×input, cache-read=0.1×input, refreshed from LiteLLM and cached to `~/.claude/.cockpit-prices.json`.
- Some simplifications are deliberate and commented (e.g. `churn_cell` uses a single cell color because comfy-table can't do per-segment coloring). Read the comment before changing such code.

### Adding a widget
1. Add a variant to `WidgetKind` and to `all()` (position sets focus order) + `title()`.
2. Add a field to `DashboardData` (`app.rs`), a `collect/<x>.rs` gatherer, and a `publish_<x>` in `refresh.rs`; wire it into one of the refresh threads.
3. Add `render/widgets/<x>.rs` and a match arm in `dashboard.rs`'s draw loop.
4. If it's a selectable table, add it to `is_table_widget`, `row_count`, and (for drill-in) the `Action::Drill` match in `event.rs`.
5. Give it a slug in `WidgetKind::key()`/`from_key()` (so it can be listed in `widgets = [...]`) and gate its collector on `enabled_widgets()` in `refresh.rs`.

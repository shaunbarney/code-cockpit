# Configuration

`code-cockpit` works with no configuration. Everything below is optional.

## Where the config lives

The first file found wins:

1. `./code-cockpit.toml` (in the directory you run it from)
2. `./claude-cockpit.toml` (the name before the rename; still read)
3. `~/.config/code-cockpit/config.toml`
4. `~/.config/claude-cockpit/config.toml` (the name before the rename; still read)

If none exists, the settings panel (`s`) creates `~/.config/code-cockpit/config.toml`
the first time you change something. A copy of every option with comments is in
[`code-cockpit.toml.example`](../code-cockpit.toml.example).

The settings panel edits the file in place with a comment-preserving writer: your
comments, ordering and unrelated keys (`[[endpoints]]`, `[rate_limit]`, …) are left
alone. If the file isn't valid TOML, the panel refuses to overwrite it and tells
you so.

## Reference

### `view`

```toml
view = "overview"
```

`"overview"` shows one table with every agent, worktree, branch and open PR,
grouped by what needs your attention. Leave it unset (or `"widgets"`) for the grid
of widgets below. Your `widgets` list is kept while the overview is on, so you can
switch back in settings.

### `widgets`

```toml
widgets = ["jobs", "worktrees"]
```

Which widgets to show, in on-screen and <kbd>Tab</kbd> order. Omit it to show them
all. Names: `worktrees`, `jobs`, `cost`, `rate`, `code`, `docker`, `ports`, `tools`,
`skills`. Unknown names are ignored, and at least one widget always stays on.

Collectors for hidden widgets **don't run**: a Jobs + Worktrees dashboard makes no
`docker`, `tokei` or port calls, and scans no usage transcripts.

One or two widgets stack full width; three or four use two columns; the terminal
size caps how many fit (3 / 6 / all).

### `[agents]` — what the Jobs list includes

| Key | Default | Meaning |
|-----|---------|---------|
| `repo_only` | `false` | Hide agents that belong to other repositories. |
| `interactive` | `true` | List interactive Claude Code sessions running in this repo. |
| `codex` | `true` | List OpenAI Codex sessions (`~/.codex/sessions`, or `$CODEX_HOME`). |
| `grok` | `true` | List Grok Build sessions (`~/.grok/sessions`, or `$GROK_HOME`). |
| `orphan_rows` | `true` | Add a `no agent` row for each worktree nothing is working on. |
| `hide_finished_hours` | `0` | Drop finished agents this many hours after they finish (`0` = keep). |

### `[worktrees]`

| Key | Default | Meaning |
|-----|---------|---------|
| `stale_days` | `3` | Unmerged work with no agent, untouched this long, is `stale`. |
| `pull_requests` | `true` | Show each branch's open PR and whether it's ready to merge. Runs `gh pr list` once a minute. |

### `discover_endpoints` and `[[endpoints]]` (Ports widget)

```toml
discover_endpoints = true

[[endpoints]]
label = "frontend"
port  = 3000

[[endpoints]]
label = "backend"
host  = "127.0.0.1"   # optional, defaults to 127.0.0.1
port  = 8080
```

The Ports widget fills itself in this order: your `[[endpoints]]`; then ports
auto-discovered from `docker-compose.yml` / `compose.yaml` (published host ports)
and `Dockerfile`s (`EXPOSE`) in the repo; then, if both are empty, live local TCP
listeners via `lsof`. Set `discover_endpoints = false` to use only your list.

### `[rate_limit]` (Rate widget)

```toml
[rate_limit]
plan           = "max5x"   # pro | max5x | max20x  -> 5h prompt cap (~20 / 100 / 400)
# prompts_5h   = 100       # explicit prompt cap (overrides `plan`)
output_per_min = 100000    # output tokens per minute (OTPM)
```

The Claude Code subscription limit is measured in **prompts per rolling 5 hours**,
which can't be detected locally, so set `plan` for a true gauge (run `/status` in
Claude Code if unsure). Anything unset auto-scales to your own busiest observed
window.

## Environment variables

| Variable | Effect |
|----------|--------|
| `CODEX_HOME` | Where to read Codex sessions from (default `~/.codex`). |
| `GROK_HOME` | Where to read Grok Build sessions from (default `~/.grok`). |
| `HOME` | Used to find `~/.claude`, the config, and the price cache. |

## Files the cockpit writes

Only two, and only when you ask or it needs to:

- your config file, when you change a setting in the panel;
- `~/.claude/.cockpit-prices.json`, a cache of model prices refreshed from
  [LiteLLM](https://github.com/BerriAI/litellm) (only when the Cost or Rate widget
  is on and you're online).

It never modifies agent session files, repositories, containers or processes.

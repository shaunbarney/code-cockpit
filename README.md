<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/logo.png" alt="" width="280">
</p>

<h1 align="center">code-cockpit</h1>

<p align="center">
  <strong>One terminal screen for all your coding agents.</strong><br>
  See what Claude Code, OpenAI Codex and Grok Build are each doing, on which worktree and branch,<br>
  and whether anything is waiting on you or ready to merge.
</p>

<p align="center">
  <a href="https://github.com/shaunbarney/code-cockpit/actions/workflows/ci.yml"><img src="https://github.com/shaunbarney/code-cockpit/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/rust-1.88%2B-orange?logo=rust" alt="Rust 1.88 or newer">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey" alt="macOS and Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#the-overview">Overview</a> ·
  <a href="#keys">Keys</a> ·
  <a href="#configuration">Configuration</a> ·
  <a href="docs/README.md">Docs</a>
</p>

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-overview.png" alt="The Overview: every agent, worktree, branch and open pull request in one table, grouped into needs you, ready to merge, working, PR open and finished" width="100%">
</p>

## Why

Run a handful of agents at once and you lose track: which one is stuck on a question, which branch is finished, which worktree is dead. `code-cockpit` puts the answer on one screen.

- **Every agent in one place:** Claude Code, OpenAI Codex and Grok Build side by side.
- **What needs you, first:** unanswered questions and approvals sort to the top.
- **What's ready to merge:** each open PR shows whether it's ready, or what's blocking it.
- **Nothing hidden:** worktrees nobody is on and PRs you haven't checked out are listed too.
- **Read-only and local:** it never stops an agent or touches a branch. No daemon, no telemetry.

## Install

You need [Rust](https://rustup.rs) 1.88 or newer, and `git`.

```bash
cargo install --git https://github.com/shaunbarney/code-cockpit --locked
```

Optional, and each only adds what it's for:

| Tool | Adds |
|------|------|
| [`gh`](https://cli.github.com), signed in | The PR column |
| `lsof` | Telling open Codex sessions from closed ones, and the Ports widget |
| `docker` | The Docker widget |

## Quick start

```bash
cd your-repo
code-cockpit
```

Press `s` and set **View** to *single overview* to get the screen above. The choice is saved.

No agents running yet? `code-cockpit --demo` shows it all with made-up data.

## The Overview

One row for every agent (even when several share a worktree), every worktree nobody is on, and every open PR that isn't checked out. Each row shows the agent, stage, worktree, branch, PR, which tool created the worktree, model, changes (`↑` commits ahead, `~` files uncommitted) and when it was last active.

| Group | What's in it |
|-------|--------------|
| **Needs you** | An agent is waiting on your answer or approval. Longest wait first. |
| **Ready to merge** | An open PR with passing checks and no conflicts. |
| **Working** | Agents busy now. |
| **PR open, not ready** | Checks running or failing, conflicts, review outstanding, or unpushed work. |
| **To review** | An agent stopped and left unmerged work behind. |
| **Unattended** | Unmerged work with nobody on it. |
| **Finished** | Done or merged. |

`Enter` opens the agent on a row, `w` opens its worktree, and `/` searches everything.

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-search.png" alt="Searching the Overview for codex, with the matches highlighted" width="100%">
</p>

### Pull request status

| Shows | Meaning |
|-------|---------|
| `#57 ready` | Checks passed, no conflicts, nothing outstanding. Merge it. |
| `#57 checks` | CI is still running. |
| `#57 failing` | A check failed. |
| `#57 conflicts` | It conflicts with the base branch. |
| `#57 changes` | A reviewer asked for changes. |
| `#57 review` | A required review hasn't happened. |
| `#57 draft` | Still a draft. |
| `#57 unpushed` | The worktree has work the PR doesn't include yet. |

A grey number with no status is a PR the agent linked that is no longer open on that branch.

## Widgets

Prefer separate panels? Set **View** to *separate widgets* and choose any of these:

| Widget | Shows |
|--------|-------|
| **Jobs** | Every agent with its stage, model, worktree and what it's doing right now |
| **Worktrees** | Every worktree with its stage, PR, agent, creator, branch and churn |
| **Cost** | Token totals and USD cost, by day and model |
| **Rate** | How close you are to Claude's 5-hour prompt and output-token limits |
| **Docker** | Containers with health, CPU, memory, ports and logs |
| **Ports** | Which dev endpoints are up, their latency and process |
| **Code** | Lines of code by language |
| **Tools** | Your most-used agent tools over the last 7 days |
| **Skills** | Your Claude Code skills, ranked by use |

<p align="center">
  <img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-dashboard.png" alt="The Jobs and Worktrees widgets stacked, showing what each agent is doing and the state of every worktree" width="100%">
</p>

<details>
<summary><strong>More screenshots</strong>: narrow terminals, worktree detail, settings, help</summary>

<br>

The Overview in a narrow terminal:

<img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-overview-compact.png" alt="The Overview in a narrow terminal" width="75%">

The widgets in a narrow terminal:

<img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-compact.png" alt="The widgets in a narrow terminal" width="75%">

A worktree, with its changed files, commits and whether it would merge cleanly:

<img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-worktree.png" alt="A worktree detail view" width="80%">

Settings:

<img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-settings.png" alt="The settings panel" width="90%">

Key help (`?`):

<img src="https://raw.githubusercontent.com/shaunbarney/code-cockpit/main/assets/screenshot-help.png" alt="The key help" width="65%">

</details>

## Keys

Vim-style; the arrow keys and mouse work too.

| Key | Action |
|-----|--------|
| `j` / `k` | Down / up |
| `h` / `l` | Left / right between widgets; back / open inside a detail view |
| `gg` / `G` | Top / bottom |
| `Ctrl-d` / `Ctrl-u` | Half a page down / up |
| `/` | Search |
| `n` / `N` | Next / previous match |
| `Enter` | Open the selected row |
| `w` | Open the row's worktree (Overview) |
| `Esc` | Clear the search or go back |
| `Tab` | Next widget |
| `e` | Expand the focused widget |
| `s` | Settings |
| `r` | Refresh now |
| `?` | Help |
| `q` | Quit |

Search jumps as you type and highlights every match. `Enter` keeps it, `Esc` cancels. Lowercase ignores case. Try `/needs`, `/ready`, `/codex`, a branch name or a PR number.

## Command line

```text
code-cockpit                       the interactive cockpit
code-cockpit --demo                the cockpit on made-up data
code-cockpit --worktrees           print the worktrees table and exit
code-cockpit --code                print worktrees and lines of code
code-cockpit --watch --interval 5  reprint every 5 seconds
```

## Configuration

None is required. Changes made in the settings panel are saved to `~/.config/code-cockpit/config.toml`, or to a `code-cockpit.toml` in your repo if you have one.

```toml
view = "overview"            # or "widgets"
widgets = ["jobs", "worktrees"]

[agents]
codex = true                 # list OpenAI Codex sessions
grok = true                  # list Grok Build sessions
hide_finished_hours = 0      # hide finished agents after N hours (0 = never)

[worktrees]
stale_days = 3               # unattended work is "stale" after N days
pull_requests = true         # show PR status (needs `gh`)
```

Every option is in the [configuration reference](docs/CONFIGURATION.md) and [`code-cockpit.toml.example`](code-cockpit.toml.example).

## Supported agents

| Agent | Read from |
|-------|-----------|
| **Claude Code**, background and interactive | `~/.claude/jobs`, `claude agents --json` |
| **OpenAI Codex** | `~/.codex/sessions` |
| **Grok Build** (including Cursor's agent) | `~/.grok/sessions` |

[How agents are read](docs/AGENTS.md) explains each stage, how "needs you" is worked out for tools that don't report it, how an agent is matched to a worktree, and how to add another tool.

## Privacy and safety

- **Read-only.** It never kills an agent, stops a container or changes a branch. The only files it writes are its own config and a price cache.
- **Local.** It reads session files and your repo on your machine, and sends none of it anywhere.
- **Network** is used for three things: `git fetch`, `gh pr list` for PR status (can be turned off), and fetching model prices for the Cost widget.

To report a security problem, see [SECURITY.md](SECURITY.md).

## Contributing

Bug reports, layout fixes and support for more agents are all welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md).

```bash
git clone https://github.com/shaunbarney/code-cockpit
cd code-cockpit
cargo run -- --demo
cargo test
```

More in the [docs](docs/README.md): [architecture](docs/ARCHITECTURE.md), [development](docs/DEVELOPMENT.md), [releasing](docs/RELEASING.md). Changes are listed in the [changelog](CHANGELOG.md).

> Formerly `claude-cockpit`. Old config file names are still read.

## Acknowledgements

Built with [ratatui](https://ratatui.rs). Line counting by [tokei](https://github.com/XAMPPRocky/tokei); price data from [LiteLLM](https://github.com/BerriAI/litellm).

## License

[MIT](LICENSE)

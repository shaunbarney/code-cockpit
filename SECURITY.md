# Security Policy

## Supported versions

`code-cockpit` is pre-1.0. Security fixes are made on the latest release only,
so please update before reporting.

| Version | Supported |
|---------|-----------|
| latest release (and `main`) | yes |
| older releases | no |

## Reporting a vulnerability

**Please don't open a public issue for a security problem.** Report it
privately through GitHub:

1. Go to the [Security tab](https://github.com/shaunbarney/code-cockpit/security/advisories/new)
   and choose **Report a vulnerability**.
2. Describe the problem, how to reproduce it, and what you think the impact is.

You can expect an acknowledgement within a few days and a fix or a plan within
a couple of weeks, depending on severity. You'll be credited in the release
notes unless you'd rather not be.

## What's in scope

`code-cockpit` is a **read-only** local tool, and that is the security model:

- It reads local files (`~/.claude`, `~/.codex`, `~/.grok`, your repo) and runs
  standard CLIs (`git`, `docker`, `lsof`, `claude agents --json`, `ps`, `gh`).
- It never kills an agent, stops a container, or changes your branches.
- It has no daemon and no telemetry. It goes to the network only for: `git fetch`
  on your repo; `gh pr list` for the PR column (read-only, off with
  `[worktrees] pull_requests = false`); and an optional price-table refresh for
  the Cost widget, which falls back to a vendored table.

Things we'd treat as vulnerabilities include: a way to make it write, delete or
execute something it shouldn't, command injection through data it reads (agent
names, branch names, session files, `docker-compose` files), leaking the contents
of your session files off the machine, and crashes or hangs caused by crafted
input files.

Things that are out of scope: issues in the agents it observes, or in `git`,
`docker`, or your terminal.

## Privacy note for screenshots and bug reports

The cockpit shows the names of your agents, repos and branches. Before sharing a
screenshot or log in an issue, check it for anything private. `code-cockpit
--demo` shows built-in demo data, which is safe to share.

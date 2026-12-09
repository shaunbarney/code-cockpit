# Contributing to code-cockpit

Thanks for your interest in improving `code-cockpit`! This is a small, focused
Rust TUI — contributions that keep it fast, dependency-light, and read-only are
very welcome.

Good first contributions: a bug fix with a test, a clearer layout at some
terminal size, or support for another coding agent (see
[docs/AGENTS.md](docs/AGENTS.md)). For anything bigger, open an issue first so we
can agree on the shape before you spend the time.

Everyone taking part is expected to follow the [code of conduct](CODE_OF_CONDUCT.md).

## Development setup

You need a recent Rust toolchain (via [`rustup`](https://rustup.rs)):

```bash
git clone https://github.com/shaunbarney/code-cockpit
cd code-cockpit
cargo build
cargo run            # launch the TUI against the current repo
```

Run it from inside a git repository with some worktrees to see real data, or try
`cargo run -- --demo` for built-in demo data. More in
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Before you open a PR

CI runs these checks (on Linux, and the tests also on macOS); please make sure
they pass locally first:

```bash
cargo fmt --all                       # format (CI checks with --check)
cargo clippy --all-targets -- -D warnings   # lint, warnings are errors
cargo test                            # unit + headless render tests
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps   # docs build clean
```

A green `cargo fmt --check`, a clippy run with zero warnings, passing tests and a
clean docs build are required to merge.

Please don't use syntax newer than the `rust-version` in `Cargo.toml`; clippy
checks this (`incompatible_msrv`).

## Design principles

Keep these in mind — they're the spirit of the project:

- **Read-only.** The cockpit inspects; it never kills a job, stops a container,
  or touches your branches. v1 is strictly observational.
- **Best-effort, never crashes.** Every data source is optional. A missing tool
  or file (`docker`, `lsof`, `~/.claude/…`) yields an empty widget, not a panic.
- **Local-first.** No daemon, no telemetry, no network for the core. The only
  network call is a best-effort price refresh that falls back to a vendored table.
- **Fast and light.** Prefer the standard library and the existing dependency set
  over pulling in new crates.

## Architecture, adding a widget, adding an agent

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the two render stacks, the
  threading and data-flow model, the agent/worktree join, the view state machine.
- [docs/AGENTS.md](docs/AGENTS.md): how each coding agent is read, and a checklist
  for adding another one.
- [`CLAUDE.md`](CLAUDE.md): a step-by-step "adding a widget" checklist (it's also
  the working notes for AI assistants used on this repo).

Read the relevant one before making structural changes.

## Tests

Tests are colocated in `#[cfg(test)] mod tests` blocks next to the code they
cover, including headless render tests that draw into a `ratatui` `TestBackend`
and assert on the buffer. New behaviour should come with a test in the same style.

## Commits & PRs

- Use clear, conventional commit messages (`feat:`, `fix:`, `docs:`, `style:`, …).
- Keep PRs small and focused; describe the change and why. The PR template has a
  short checklist.
- User-visible changes get a line in `CHANGELOG.md` under `[Unreleased]`.
- If you change how the UI looks, regenerate the screenshots with
  `scripts/screenshots.sh`.
- By contributing you agree your work is released under the project's
  [MIT license](LICENSE).

## Sharing output safely

The cockpit shows names of your agents, repos and branches. Check screenshots and
logs for anything private before posting them in an issue; `--demo` output is
always safe to share.

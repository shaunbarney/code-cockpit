# Development

## Setup

You need a recent stable Rust toolchain ([rustup](https://rustup.rs)). The minimum
supported version is in `Cargo.toml` (`rust-version`).

```bash
git clone https://github.com/shaunbarney/code-cockpit
cd code-cockpit
cargo build
cargo run                  # the TUI, against the repo you're in
cargo run -- --demo        # the TUI on built-in demo data (no agents needed)
```

The cockpit reads the **current directory's** git repo, so to see real data run it
from inside a repo that has worktrees and, ideally, some agents running.

## The checks CI runs

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
cargo test --all
```

CI runs the tests on Linux and macOS. Please run all four before opening a PR.

## Tests

Tests sit next to the code in `#[cfg(test)] mod tests` blocks. Two styles to copy:

- **Pure logic with fixtures.** The collectors parse real session lines (see
  `collect/codex.rs`, `collect/grok.rs`), and `collect/link.rs` has no IO at all, so
  every rule is covered by a small table-style test.
- **Headless render tests.** Widgets draw into a ratatui `TestBackend`; the test
  turns the buffer into text and asserts on it (see `render/widgets/jobs.rs`).

New behaviour should come with a test in the same style.

## Trying a change against real agents

Layout and data bugs often only show with real, messy sessions. A headless run
keeps you out of your own terminal:

```bash
cargo install --path . --locked      # install the build you're testing
tmux -L cockpit-test new-session -d -s t -x 196 -y 50 'code-cockpit'
sleep 8
tmux -L cockpit-test capture-pane -p -t t     # the screen, as text
tmux -L cockpit-test kill-server
```

Use a separate tmux socket (`-L`) so you never touch your own sessions.

## Screenshots

The README screenshots are rendered from the built-in demo data, so they never
contain anything private:

```bash
scripts/screenshots.sh     # needs Google Chrome and python3 with Pillow
```

It writes `assets/screenshot-*.png`. `code-cockpit --snapshot FILE --size COLSxROWS
--view overview|dashboard|search|worktree|help|settings` writes the HTML page it
screenshots (hidden flag). If you
change how the UI looks, regenerate and commit them. If you add a tool or a state
worth showing, add it to `src/demo.rs`.

## Adding things

- **A widget:** see the checklist in [`CLAUDE.md`](../CLAUDE.md#adding-a-widget).
- **Another coding agent:** see [AGENTS.md](AGENTS.md#adding-another-coding-agent).
- **A config option:** add it to the struct in `config.rs` (with a default), write it
  in `config::apply_settings` if the panel edits it, and document it in
  [CONFIGURATION.md](CONFIGURATION.md) and `code-cockpit.toml.example`.

## Disk space note

Debug builds of this crate are large (tokei and ratatui). If you're short on disk,
build with `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test`, and
`cargo clean` between runs.

## `CLAUDE.md`

`CLAUDE.md` holds working notes for AI coding assistants used on this repo. It's
also a decent short tour of the code; the human-oriented version is
[ARCHITECTURE.md](ARCHITECTURE.md).

use code_cockpit::{collect, event, render};

use clap::Parser;
use render::Mode;

/// code-cockpit — a live, read-only terminal dashboard for coding agents (Claude Code, Codex) and your dev environment.
///
/// Run with no arguments to launch the interactive cockpit. The one-shot flags
/// (`--worktrees`, `--code`, `--watch`) print a static table instead, handy for scripts.
#[derive(Parser)]
#[command(
    name = "code-cockpit",
    about = "A read-only terminal dashboard for coding agents (Claude Code, Codex) — agents, worktrees, cost, rate-limit headroom, Docker, and tool usage",
    version
)]
struct Cli {
    /// Force the interactive cockpit (this is the default with no flags).
    #[arg(long)]
    tui: bool,
    /// One-shot: worktrees table only.
    #[arg(long, conflicts_with = "code")]
    worktrees: bool,
    /// One-shot: worktrees + repo LOC, stacked vertically.
    #[arg(long)]
    code: bool,
    /// Refresh the one-shot render in place continuously.
    #[arg(long)]
    watch: bool,
    /// Refresh seconds for the one-shot `--watch` render.
    #[arg(long, default_value_t = 10.0)]
    interval: f64,
}

fn main() {
    let cli = Cli::parse();
    let root = collect::git::repo_root();

    // Default (no one-shot flag) launches the interactive cockpit.
    let wants_oneshot = cli.worktrees || cli.code || cli.watch;
    if cli.tui || !wants_oneshot {
        if let Err(e) = event::run(&root) {
            eprintln!("code-cockpit: error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let mode = if cli.worktrees {
        Mode::Worktrees
    } else if cli.code {
        Mode::Code
    } else {
        Mode::Side
    };

    if cli.watch {
        render::watch(&root, mode, cli.interval);
    } else {
        collect::git::fetch_origin(&root);
        println!("{}", render::build_frame(&root, mode, ""));
    }
}

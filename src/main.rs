use code_cockpit::{collect, event, render};

use clap::Parser;
use render::Mode;

/// code-cockpit — a live, read-only terminal dashboard for coding agents (Claude Code, Codex, Grok Build) and your dev environment.
///
/// Run with no arguments to launch the interactive cockpit. The one-shot flags
/// (`--worktrees`, `--code`, `--watch`) print a static table instead, handy for scripts.
#[derive(Parser)]
#[command(
    name = "code-cockpit",
    about = "A read-only terminal dashboard for coding agents (Claude Code, Codex, Grok Build) — agents, worktrees, cost, rate-limit headroom, Docker, and tool usage",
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
    /// Explore the cockpit on built-in demo data (an invented repo with Claude
    /// Code, Codex and Grok Build agents); nothing is read from this machine.
    #[arg(long)]
    demo: bool,
    /// Write the demo as an HTML page (for README screenshots).
    #[arg(long, hide = true, value_name = "FILE")]
    snapshot: Option<std::path::PathBuf>,
    /// Snapshot size in terminal cells, `COLSxROWS`.
    #[arg(long, hide = true, default_value = "160x44")]
    size: String,
    /// Snapshot view: `overview`, `dashboard`, `search`, `worktree`, `help` or `settings`.
    #[arg(long, hide = true, default_value = "overview")]
    view: String,
}

fn main() {
    let cli = Cli::parse();
    if let Some(out) = &cli.snapshot {
        let (cols, rows) = cli
            .size
            .split_once('x')
            .and_then(|(c, r)| Some((c.parse().ok()?, r.parse().ok()?)))
            .unwrap_or((160, 44));
        let html = code_cockpit::demo::snapshot(cols, rows, &cli.view);
        if let Err(e) = std::fs::write(out, html) {
            eprintln!("code-cockpit: can't write {}: {e}", out.display());
            std::process::exit(1);
        }
        return;
    }
    if cli.demo {
        if let Err(e) = event::run_demo() {
            eprintln!("code-cockpit: error: {e}");
            std::process::exit(1);
        }
        return;
    }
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

//! A self-contained demo: an invented repo (`acme`) with Claude Code, Codex
//! and Grok Build agents in every state, for `--demo` and the README
//! screenshots (`--snapshot`). Nothing here touches the real machine.
//!
//! The raw agents and worktrees go through the real `collect::link` join, so
//! what you see is the same pipeline the live dashboard runs.

use std::sync::{Arc, Mutex};

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

use crate::app::{App, DashboardData, Detail, View};
use crate::collect::git::Worktree;
use crate::collect::git_detail::{CommitRow, FileChange, MergeStatus, WorktreeDetail};
use crate::collect::jobs::{Job, JobKind, Tool};
use crate::collect::link::{link, LinkCfg};
use crate::collect::prs::{OpenPr, Pr, PrState};
use crate::config::Config;
use crate::theme::Theme;

const ROOT: &str = "/home/dev/acme";

fn wt(path: &str, branch: &str, ahead: u32, dirty: u32, ago_secs: i64, now: i64) -> Worktree {
    Worktree {
        name: path.rsplit('/').next().unwrap_or(path).to_string(),
        path: path.to_string(),
        branch: branch.to_string(),
        ahead,
        dirty,
        committed: (ahead * 87, ahead * 19),
        uncommitted: (dirty * 23, dirty * 6),
        last_commit: Some(now - ago_secs),
        ..Default::default()
    }
}

/// The demo's agents and worktrees, already joined and sorted.
pub fn data(now: i64) -> (Vec<Job>, Vec<Worktree>) {
    let claude_wt = |n: &str| format!("{ROOT}/.claude/worktrees/{n}");
    let mut merged = wt(&claude_wt("docs-refresh"), "docs/refresh", 2, 0, 7_200, now);
    merged.landed = true;
    let mut wts = vec![
        wt(
            &claude_wt("auth-refactor"),
            "feat/auth-refactor",
            6,
            4,
            300,
            now,
        ),
        wt(
            &claude_wt("webhook-retries"),
            "fix/webhook-retries",
            3,
            0,
            900,
            now,
        ),
        merged,
        wt(
            "/home/dev/.codex/worktrees/a1f3/acme",
            "codex/search-pagination",
            4,
            7,
            120,
            now,
        ),
        wt(
            "/home/dev/acme-flaky-tests",
            "fix/flaky-checkout",
            1,
            2,
            1_800,
            now,
        ),
        wt(
            "/home/dev/.grok/worktrees/acme/onboarding",
            "feat/mobile-onboarding",
            5,
            9,
            60,
            now,
        ),
        wt(
            &claude_wt("spike-graphql"),
            "spike/graphql",
            2,
            0,
            2 * 86_400,
            now,
        ),
        wt(
            &claude_wt("legacy-export"),
            "chore/legacy-export",
            3,
            1,
            9 * 86_400,
            now,
        ),
    ];

    // Open pull requests, one in each state worth showing.
    for (branch, number, state) in [
        ("feat/auth-refactor", 212, PrState::Running),
        ("codex/search-pagination", 215, PrState::Unpushed),
        ("spike/graphql", 209, PrState::Ready),
        ("chore/legacy-export", 187, PrState::Failing),
    ] {
        if let Some(w) = wts.iter_mut().find(|w| w.branch == branch) {
            w.pr = Some(Pr { number, state });
        }
    }

    let job = |name: &str, tool: Tool, model: &str, state: &str, started: i64, active: i64| Job {
        id: format!("demo-{name}"),
        name: name.to_string(),
        state: state.to_string(),
        tool,
        model: model.to_string(),
        cwd: ROOT.to_string(),
        origin_cwd: ROOT.to_string(),
        created_at: Some(now - started),
        updated_at: Some(now - active),
        ..Default::default()
    };
    let in_wt = |mut j: Job, path: String| {
        j.worktree_path = Some(path);
        j
    };
    // Codex and Grok sessions stay rooted in the main checkout; the join
    // places them by the checkouts their tool calls touch.
    let touching = |mut j: Job, path: &str| {
        j.live_cwd = Some(ROOT.to_string());
        j.touched = vec![path.to_string(); 12];
        j
    };

    let mut jobs = vec![
        in_wt(
            Job {
                detail: "Moving session refresh into the token service; 41/44 tests green".into(),
                prs: vec!["212".into()],
                tempo: "active".into(),
                ..job("AuthRefactor", Tool::Claude, "claude-opus-5-5", "working", 3 * 3_600, 20)
            },
            claude_wt("auth-refactor"),
        ),
        in_wt(
            Job {
                needs: "approve Bash: git push origin fix/webhook-retries".into(),
                ..job("WebhookRetries", Tool::Claude, "claude-fable-5-2", "blocked", 5 * 3_600, 240)
            },
            claude_wt("webhook-retries"),
        ),
        in_wt(
            Job {
                detail: "Docs site rebuilt with the new API reference; PR #208 merged".into(),
                prs: vec!["208".into()],
                ..job("DocsRefresh", Tool::Claude, "claude-opus-5-5", "done", 8 * 3_600, 7_200)
            },
            claude_wt("docs-refresh"),
        ),
        Job {
            kind: JobKind::Interactive,
            live_status: Some("busy".into()),
            detail: "Explaining how the rate limiter buckets requests".into(),
            ..job("acme", Tool::Claude, "claude-sonnet-5-5", "working", 1_500, 5)
        },
        touching(
            Job {
                detail: "Cursor-based pagination wired through the search API; updating the OpenAPI spec"
                    .into(),
                effort: "xhigh".into(),
                prs: vec!["215".into()],
                ..job("SearchPagination", Tool::Codex, "gpt-6-astra", "working", 2 * 3_600, 40)
            },
            "/home/dev/.codex/worktrees/a1f3/acme",
        ),
        touching(
            Job {
                needs: "Want me to quarantine the 3 flaky checkout tests, or fix them first?".into(),
                ..job("FlakyTests", Tool::Codex, "gpt-6-astra", "blocked", 4 * 3_600, 600)
            },
            "/home/dev/acme-flaky-tests",
        ),
        touching(
            Job {
                detail: "Reworking the onboarding carousel for small screens".into(),
                tempo: "active".into(),
                ..job("MobileOnboarding", Tool::Grok, "grok-4.7", "working", 3_600, 12)
            },
            "/home/dev/.grok/worktrees/acme/onboarding",
        ),
        touching(
            Job {
                detail: "Profiling the image pipeline: p95 down from 840 ms to 310 ms".into(),
                ..job("PerfAudit", Tool::Grok, "grok-4.7", "working", 2 * 3_600, 75)
            },
            "/home/dev/acme-infra",
        ),
        Job {
            detail: "Release notes for v2.4 drafted in CHANGELOG.md".into(),
            ..job("ReleaseNotes", Tool::Grok, "grok-4.7", "done", 6 * 3_600, 3 * 3_600)
        },
    ];
    // The interactive session is live in the main checkout.
    jobs[3].live_cwd = Some(ROOT.to_string());

    let cfg = LinkCfg {
        root: ROOT.to_string(),
        orphan_rows: false,
        ..Default::default()
    };
    link(jobs, &[], wts, &cfg, now)
}

/// Every open PR in the demo repo: those on a worktree, plus one that has no
/// checkout (only the overview shows it).
fn open_prs(wts: &[Worktree]) -> Vec<OpenPr> {
    let mut open: Vec<OpenPr> = wts
        .iter()
        .filter_map(|w| {
            w.pr.as_ref().map(|p| OpenPr {
                number: p.number,
                branch: w.branch.clone(),
                head: String::new(),
                state: p.state,
            })
        })
        .collect();
    open.push(OpenPr {
        number: 204,
        branch: "deps/bump-tokio".into(),
        head: String::new(),
        state: PrState::Ready,
    });
    open
}

/// An `App` showing the demo in the single overview; `s` switches to the
/// Jobs + Worktrees grid.
pub fn app(now: i64) -> App {
    let cfg = Config {
        view: "overview".into(),
        widgets: Some(vec!["jobs".into(), "worktrees".into()]),
        ..Config::default()
    };
    let mut app = App::with_config(Theme::default(), cfg, None);
    app.demo = true;
    let (jobs, worktrees) = data(now);
    app.data = Arc::new(Mutex::new(DashboardData {
        jobs,
        open_prs: open_prs(&worktrees),
        worktrees,
        wt_gen: 1,
        rev: 1,
        ..Default::default()
    }));
    app
}

// ---------------------------------------------------------------------------
// HTML snapshot (rendered to PNG by scripts/screenshots.sh)

/// CSS colour for a ratatui colour; `None` means the terminal default.
fn css(c: Color) -> Option<String> {
    let rgb = |r: u8, g: u8, b: u8| Some(format!("#{r:02x}{g:02x}{b:02x}"));
    match c {
        Color::Reset => None,
        Color::Black => rgb(0x1e, 0x1f, 0x29),
        Color::Red => rgb(0xf8, 0x71, 0x71),
        Color::Green => rgb(0x4a, 0xde, 0x80),
        Color::Yellow => rgb(0xfa, 0xcc, 0x15),
        Color::Blue => rgb(0x60, 0xa5, 0xfa),
        Color::Magenta => rgb(0xc0, 0x84, 0xfc),
        Color::Cyan => rgb(0x22, 0xd3, 0xee),
        Color::Gray => rgb(0xa1, 0xa1, 0xaa),
        Color::DarkGray => rgb(0x6b, 0x6f, 0x80),
        Color::LightRed => rgb(0xfc, 0xa5, 0xa5),
        Color::LightGreen => rgb(0x86, 0xef, 0xac),
        Color::LightYellow => rgb(0xfd, 0xe0, 0x47),
        Color::LightBlue => rgb(0x93, 0xc5, 0xfd),
        Color::LightMagenta => rgb(0xd8, 0xb4, 0xfe),
        Color::LightCyan => rgb(0x67, 0xe8, 0xf9),
        Color::White => rgb(0xfa, 0xfa, 0xfa),
        Color::Rgb(r, g, b) => rgb(r, g, b),
        Color::Indexed(_) => None,
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A rendered frame as a self-contained HTML page: the terminal in a window,
/// one `<span>` per run of identically styled cells.
pub fn to_html(buf: &Buffer, title: &str) -> String {
    const FG: &str = "#d4d4dc";
    const BG: &str = "#15161f";
    let mut body = String::new();
    for y in 0..buf.area.height {
        let mut run_style = String::new();
        let mut run_text = String::new();
        let flush = |style: &str, text: &str, out: &mut String| {
            if text.is_empty() {
                return;
            }
            if style.is_empty() {
                out.push_str(&escape(text));
            } else {
                out.push_str(&format!("<span style=\"{style}\">{}</span>", escape(text)));
            }
        };
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            if sym.is_empty() {
                continue; // trailing half of a wide character
            }
            let (mut fg, mut bg) = (css(cell.fg), css(cell.bg));
            let m = cell.modifier;
            if m.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
                fg = fg.or(Some(BG.to_string()));
                bg = bg.or(Some(FG.to_string()));
            }
            let mut style = String::new();
            if let Some(c) = fg {
                style.push_str(&format!("color:{c};"));
            }
            if let Some(c) = bg {
                style.push_str(&format!("background:{c};"));
            }
            if m.contains(Modifier::BOLD) {
                style.push_str("font-weight:700;");
            }
            if m.contains(Modifier::DIM) {
                style.push_str("opacity:.6;");
            }
            if m.contains(Modifier::ITALIC) {
                style.push_str("font-style:italic;");
            }
            if m.contains(Modifier::CROSSED_OUT) {
                style.push_str("text-decoration:line-through;");
            }
            if style != run_style {
                flush(&run_style, &run_text, &mut body);
                run_text.clear();
                run_style = style;
            }
            run_text.push_str(sym);
        }
        flush(&run_style, &run_text, &mut body);
        body.push('\n');
    }
    format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"><title>{title}</title>
<style>
  html,body {{ margin:0; background:#0b0c12; }}
  .win {{ display:inline-block; margin:56px; background:{BG}; border:1px solid #2b2d3c;
          border-radius:12px; overflow:hidden; }}
  .bar {{ height:34px; display:flex; align-items:center; gap:8px; padding:0 14px;
          background:#1c1d29; border-bottom:1px solid #2b2d3c;
          font:600 12px -apple-system,BlinkMacSystemFont,sans-serif; color:#8b8ea3; }}
  .dot {{ width:12px; height:12px; border-radius:50%; }}
  .t {{ flex:1; text-align:center; margin-right:52px; }}
  pre {{ margin:0; padding:14px 16px 16px; color:{FG};
         font:13px/1.18 "SF Mono","JetBrains Mono",Menlo,monospace; }}
</style></head>
<body><div class="win">
<div class="bar"><span class="dot" style="background:#ff5f57"></span><span class="dot" style="background:#febc2e"></span><span class="dot" style="background:#28c840"></span><span class="t">{title}</span></div>
<pre>{body}</pre></div></body></html>
"#,
        title = escape(title),
    )
}

/// A made-up worktree detail, for the drill-in screenshot.
fn sample_detail() -> WorktreeDetail {
    let file = |path: &str, added, deleted, staged| FileChange {
        path: path.into(),
        added,
        deleted,
        staged,
    };
    let commit = |short: &str, subject: &str, age: &str| CommitRow {
        short: short.into(),
        subject: subject.into(),
        age: age.into(),
    };
    WorktreeDetail {
        name: "auth-refactor".into(),
        branch: "feat/auth-refactor".into(),
        path: format!("{ROOT}/.claude/worktrees/auth-refactor"),
        committed_files: vec![
            file("src/auth/token_service.rs", 214, 38, false),
            file("src/auth/session.rs", 96, 61, false),
            file("src/http/middleware.rs", 41, 12, false),
            file("tests/auth_flow.rs", 171, 3, false),
        ],
        uncommitted_files: vec![
            file("src/auth/refresh.rs", 64, 9, true),
            file("src/config.rs", 12, 2, false),
        ],
        commits: vec![
            commit(
                "9f2c1ab",
                "move session refresh into the token service",
                "20m",
            ),
            commit("41d07e3", "rotate refresh tokens on use", "1h"),
            commit("c8a55f0", "cover expiry and clock skew", "2h"),
        ],
        merge: MergeStatus::Clean,
    }
}

/// Render the demo at `cols`×`rows` as an HTML page. `view` picks what's on
/// screen: `overview` (default), `dashboard` (separate widgets), `search`,
/// `worktree`, `help` or `settings`.
pub fn snapshot(cols: u16, rows: u16, view: &str) -> String {
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    use ratatui::Terminal;
    let now = chrono::Utc::now().timestamp();
    let mut app = app(now);
    if view == "dashboard" {
        app.cfg.lock().unwrap().set_overview(false);
        app.sync_visible();
    }
    let mut term = Terminal::new(TestBackend::new(cols, rows)).expect("test backend");
    // Draw twice: the first frame records the layout the second one uses
    // (table offsets, hit maps).
    for pass in 0..2 {
        term.draw(|f| crate::render::dashboard::render(f, &mut app))
            .expect("draw");
        if pass == 1 {
            break;
        }
        match view {
            "settings" => app.open_settings(),
            "help" => app.show_help = true,
            "search" => {
                crate::search::open(&mut app);
                for c in "codex".chars() {
                    crate::search::type_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
                }
            }
            "worktree" => {
                app.wt_detail = Some(sample_detail());
                app.detail_table.select(Some(0));
                app.view = View::Detail(Detail::Worktree);
            }
            _ => {}
        }
    }
    to_html(term.backend().buffer(), "code-cockpit — ~/dev/acme")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::jobs::AgentStage;

    #[test]
    fn demo_covers_every_tool_and_the_states_worth_showing() {
        let (jobs, wts) = data(1_800_000_000);
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok] {
            assert!(jobs.iter().any(|j| j.tool == tool), "{tool:?}");
        }
        for stage in [AgentStage::NeedsYou, AgentStage::Working, AgentStage::Done] {
            assert!(jobs.iter().any(|j| j.stage() == stage), "{stage:?}");
        }
        let place = |n: &str| jobs.iter().find(|j| j.name == n).unwrap().place.clone();
        // Placed by the paths they touch, as live Codex / Grok sessions are.
        assert_eq!(place("SearchPagination"), "acme");
        assert_eq!(place("MobileOnboarding"), "onboarding");
        assert_eq!(place("PerfAudit"), "↗ acme-infra");
        let made = |n: &str| wts.iter().find(|w| w.name == n).unwrap().created_in.clone();
        assert_eq!(made("onboarding"), "Grok Build");
        assert_eq!(made("acme-flaky-tests"), "Codex");
        assert!(wts.iter().any(|w| w.name == "main"));
        assert!(wts.iter().any(|w| w.name == "↗ acme-infra"));
        use crate::collect::git::Stage;
        for stage in [
            Stage::NeedsYou,
            Stage::Working,
            Stage::Merged,
            Stage::Stale,
            Stage::Parked,
        ] {
            assert!(wts.iter().any(|w| w.stage == stage), "{stage:?}");
        }
    }

    #[test]
    fn snapshot_is_a_self_contained_page() {
        let html = snapshot(150, 40, "dashboard");
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("AuthRefactor") && html.contains("MobileOnboarding"));
        assert!(html.contains("✻") && html.contains("◎") && html.contains("✕"));
        assert!(!html.contains("<script"));
        let settings = snapshot(150, 40, "settings");
        assert!(settings.contains("Settings"));
    }
}

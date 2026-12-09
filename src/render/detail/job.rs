//! Full-screen detail view for a single Claude Code background job.

use ratatui::layout::{Constraint, Layout};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
};
use ratatui::Frame;

use crate::collect::jobs::{AgentStage, Job, JobEvent, JobKind, Tool};
use crate::theme::Theme;
use crate::util::{ago, ellipsize, thousands, worktree_label};

/// Colour a state string using theme semantics.
fn state_style(state: &str, theme: &Theme) -> Style {
    match state {
        "working" => Style::new().fg(theme.ok),
        "blocked" => Style::new().fg(theme.warn),
        _ => theme.dim_style(),
    }
}

/// Render the full-screen job detail view.
///
/// Layout: 7-line header block (bordered) + body timeline block (rest).
pub fn render(
    f: &mut Frame,
    area: ratatui::layout::Rect,
    job: &Job,
    events: &[JobEvent],
    theme: &Theme,
    now: i64,
    scroll: u16,
) {
    let chunks = Layout::vertical([Constraint::Length(7), Constraint::Min(0)]).split(area);

    render_header(f, chunks[0], job, theme, now);
    render_timeline(f, chunks[1], events, theme, scroll);
}

fn render_header(f: &mut Frame, area: ratatui::layout::Rect, job: &Job, theme: &Theme, now: i64) {
    // Codex thread names can be a whole sentence.
    let title = format!(
        " Job · {} ",
        ellipsize(&job.name, area.width.saturating_sub(12) as usize)
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(theme.title());

    let stage = job.stage();
    let kind = match (job.tool, job.kind) {
        (Tool::Codex, _) => "Codex session",
        (Tool::Grok, _) => "Grok Build session",
        (_, JobKind::Background) => "background agent",
        (_, JobKind::Interactive) => "interactive session",
        (_, JobKind::Orphan) => "worktree with no agent",
    };
    let worktree = if job.worktree_path.is_some() || job.place.is_empty() {
        worktree_label(job.worktree_branch.as_deref(), job.worktree_path.as_deref())
    } else {
        job.place.clone()
    };
    let branch = job
        .worktree_branch
        .as_deref()
        .filter(|b| !b.is_empty())
        .map(|b| format!("  ({b})"))
        .unwrap_or_default();
    let prs = if job.prs.is_empty() {
        "—".to_string()
    } else {
        job.prs
            .iter()
            .map(|p| format!("#{p}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let doing_style = match stage {
        AgentStage::NeedsYou => Style::new().fg(theme.warn),
        AgentStage::Failed => Style::new().fg(theme.err),
        _ => Style::new(),
    };
    let width = area.width.saturating_sub(2) as usize;
    let label = |s: &'static str| Span::styled(s, theme.dim_style());

    let lines: Vec<Line> = vec![
        Line::from(vec![
            label("Stage     "),
            Span::styled(stage.label(), Style::new().fg(theme.agent(stage))),
            Span::styled(format!("  ·  {kind}"), theme.dim_style()),
            Span::styled(
                if job.model.is_empty() {
                    String::new()
                } else {
                    let effort = if job.effort.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", job.effort)
                    };
                    format!("  ·  model {}{effort}", job.model)
                },
                theme.dim_style(),
            ),
        ]),
        Line::from(vec![
            label("Worktree  "),
            Span::raw(worktree),
            Span::styled(branch, theme.dim_style()),
        ]),
        Line::from(vec![
            label("When      "),
            Span::raw(format!("started {}", ago(now, job.created_at))),
            Span::styled("  ·  ", theme.dim_style()),
            Span::raw(format!("last active {}", ago(now, job.updated_at))),
        ]),
        Line::from(vec![
            label("PRs       "),
            Span::styled(prs, Style::new().fg(theme.accent)),
            Span::styled(
                format!(
                    "  ·  {} tokens  ·  {} running, {} queued",
                    thousands(job.tokens),
                    job.tasks,
                    job.queued
                ),
                theme.dim_style(),
            ),
        ]),
        Line::from(vec![
            label("Doing     "),
            Span::styled(
                ellipsize(&job.doing(), width.saturating_sub(10)),
                doing_style,
            ),
        ]),
    ];

    let p = Paragraph::new(Text::from(lines)).block(block);
    f.render_widget(p, area);
}

fn render_timeline(
    f: &mut Frame,
    area: ratatui::layout::Rect,
    events: &[JobEvent],
    theme: &Theme,
    scroll: u16,
) {
    let n = events.len();
    let title = format!(" Timeline ({n} events) ");
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(theme.title());

    if events.is_empty() {
        let p = Paragraph::new(Line::from(Span::styled(
            "no timeline events",
            theme.dim_style(),
        )))
        .block(block);
        f.render_widget(p, area);
        return;
    }

    // Build lines: each event on its own line.
    let max_width = area.width.saturating_sub(4) as usize; // borders + scrollbar
    let lines: Vec<Line> = events
        .iter()
        .map(|ev| {
            let tag = format!("[{}]", ev.state);
            let tag_sp = Span::styled(tag, state_style(&ev.state, theme));

            let body = if !ev.text.is_empty() && ev.text != ev.detail {
                format!(" {} — {}", ev.detail, ev.text)
            } else {
                format!(" {}", ev.detail)
            };

            // Truncate long body to avoid wrapping.
            let body_trimmed = if body.chars().count() > max_width.saturating_sub(10) {
                let cut: String = body.chars().take(max_width.saturating_sub(11)).collect();
                format!("{cut}…")
            } else {
                body
            };

            Line::from(vec![tag_sp, Span::raw(body_trimmed)])
        })
        .collect();

    let inner = block.inner(area);
    let p = Paragraph::new(Text::from(lines))
        .block(block)
        .scroll((scroll, 0));
    f.render_widget(p, area);

    // Scrollbar on the right side.
    let mut sb_state = ScrollbarState::new(n).position(scroll as usize);
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight);
    f.render_stateful_widget(scrollbar, inner, &mut sb_state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::jobs::{Job, JobEvent};
    use crate::theme::Theme;
    use ratatui::{backend::TestBackend, Terminal};

    fn buffer_text(buf: &ratatui::buffer::Buffer) -> String {
        buf.content.iter().map(|c| c.symbol()).collect()
    }

    fn mk_job(name: &str) -> Job {
        Job {
            id: "test-job-001".into(),
            name: name.into(),
            state: "working".into(),
            tempo: "active".into(),
            intent: "Implement the governour cockpit detail view".into(),
            tasks: 3,
            queued: 1,
            cwd: "/repo".into(),
            worktree_path: Some("/repo/.claude/worktrees/governour-cockpit".into()),
            worktree_branch: Some("feat/demo".into()),
            created_at: Some(1_000_000),
            updated_at: Some(1_000_060),
            detail: "PR #47 CI started".into(),
            prs: vec!["47".into()],
            tokens: 146_595,
            ..Default::default()
        }
    }

    fn mk_event(state: &str, detail: &str, text: &str) -> JobEvent {
        JobEvent {
            at: 1_000_000,
            state: state.into(),
            detail: detail.into(),
            text: text.into(),
        }
    }

    #[test]
    fn renders_job_detail_with_events() {
        let job = mk_job("GovernourCockpit");
        let events = vec![
            mk_event("working", "starting build", "cargo build started"),
            mk_event("working", "tests passing", "27 tests passed"),
        ];
        let theme = Theme::default();

        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        term.draw(|f| {
            render(
                f,
                ratatui::layout::Rect {
                    x: 0,
                    y: 0,
                    width: 120,
                    height: 24,
                },
                &job,
                &events,
                &theme,
                1_001_000,
                0,
            );
        })
        .unwrap();

        let s = buffer_text(term.backend().buffer());
        assert!(
            s.contains("GovernourCockpit"),
            "expected job name in buffer"
        );
        assert!(
            s.contains("Worktree"),
            "expected 'Worktree' label in header"
        );
        // The header answers: what stage, since when, which PR, doing what.
        for want in [
            "working",
            "background agent",
            "(feat/demo)",
            "started 16m ago",
            "last active 15m ago",
            "#47",
            "146,595 tokens",
            "3 running, 1 queued",
            "PR #47 CI started",
        ] {
            assert!(s.contains(want), "expected {want:?} in header");
        }
        assert!(
            s.contains("governour-cockpit"),
            "expected worktree folder name in header (folder wins over branch)"
        );
        assert!(
            s.contains("starting build"),
            "expected first event detail in buffer"
        );
        assert!(
            s.contains("tests passing"),
            "expected second event detail in buffer"
        );
    }
}

//! Jobs widget: every Claude Code agent, what stage it's at, where it's working
//! and since when.

use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Padding, Paragraph, Row, Table, TableState,
};
use ratatui::Frame;

use crate::collect::jobs::{AgentStage, Job, JobKind};
use crate::theme::Theme;
use crate::util::{ago, ellipsize, model_label};

/// Column set, chosen from the widget's inner width.
#[derive(Clone, Copy, PartialEq)]
enum Tier {
    /// `● Agent Stage Model Worktree Doing PR Started Active`
    Wide,
    /// Drops `PR`.
    Mid,
    /// `● Agent Stage Model Worktree Active`
    Narrow,
    /// Drops `Model` too.
    Tiny,
}

fn tier(inner_w: u16) -> Tier {
    match inner_w {
        124.. => Tier::Wide,
        104..=123 => Tier::Mid,
        66..=103 => Tier::Narrow,
        _ => Tier::Tiny,
    }
}

/// `" Jobs · 1 needs you · 4 working · 5 done "` — the at-a-glance count.
fn title(jobs: &[Job], theme: &Theme, hidden: usize) -> Line<'static> {
    let mut spans = vec![Span::styled(
        " Jobs ",
        Style::new().add_modifier(Modifier::BOLD),
    )];
    let stages = [
        AgentStage::NeedsYou,
        AgentStage::Working,
        AgentStage::Idle,
        AgentStage::Failed,
        AgentStage::Done,
        AgentStage::Stopped,
    ];
    for stage in stages {
        let n = jobs.iter().filter(|j| j.stage() == stage).count();
        if n > 0 {
            let label = if stage == AgentStage::NeedsYou && n > 1 {
                "need you"
            } else {
                stage.label()
            };
            spans.push(Span::styled("· ", theme.dim_style()));
            spans.push(Span::styled(
                format!("{n} {label} "),
                Style::new().fg(theme.agent(stage)),
            ));
        }
    }
    if hidden > 0 {
        spans.push(Span::styled("· ", theme.dim_style()));
        spans.push(Span::styled(
            format!("↓ {hidden} more "),
            Style::new().fg(theme.warn),
        ));
    }
    Line::from(spans)
}

/// `#43` / `#43 +1` — the newest PR, plus how many more.
fn pr_text(prs: &[String]) -> String {
    match prs {
        [] => String::new(),
        [one] => format!("#{one}"),
        [.., last] => format!("#{last} +{}", prs.len() - 1),
    }
}

/// Render the Jobs table into `area`. `now` is epoch seconds.
pub fn render(
    f: &mut Frame,
    area: Rect,
    jobs: &[Job],
    theme: &Theme,
    focused: bool,
    state: &mut TableState,
    now: i64,
) {
    let border_style = if focused {
        Style::new().fg(theme.focus_border)
    } else {
        theme.dim_style()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title(
            jobs,
            theme,
            // Rows that don't fit below the fold (borders + header = 3).
            jobs.len()
                .saturating_sub((area.height as usize).saturating_sub(3)),
        ))
        .border_style(border_style)
        .padding(Padding::horizontal(1));

    if jobs.is_empty() {
        let hint =
            "no agents here — start one with `claude --bg`, or press s to change what's listed";
        f.render_widget(
            Paragraph::new(Span::styled(hint, theme.dim_style())).block(block),
            area,
        );
        return;
    }

    // Borders plus a column of padding on each side.
    let inner_w = area.width.saturating_sub(4);
    let t = tier(inner_w);
    let longest = |get: &dyn Fn(&Job) -> usize, lo: usize, hi: usize| {
        jobs.iter().map(get).max().unwrap_or(lo).clamp(lo, hi) as u16
    };
    let (name_cap, place_cap) = if t == Tier::Wide { (22, 24) } else { (18, 20) };
    let name_w = longest(&|j| j.name.chars().count(), 5, name_cap);
    let place_w = longest(&|j| j.place.chars().count(), 8, place_cap);
    let models: Vec<String> = jobs.iter().map(|j| model_label(&j.model)).collect();
    let model_w = models
        .iter()
        .map(|m| m.chars().count())
        .max()
        .unwrap_or(0)
        .clamp(5, 12) as u16;

    const DOT: u16 = 2;
    const STAGE: u16 = 9;
    const PR: u16 = 7;
    const WHEN: u16 = 8;
    const GAP: u16 = 2;
    let (widths, header): (Vec<Constraint>, Vec<&str>) = match t {
        Tier::Wide => (
            vec![
                Constraint::Length(DOT),
                Constraint::Length(name_w),
                Constraint::Length(STAGE),
                Constraint::Length(model_w),
                Constraint::Length(place_w),
                Constraint::Fill(1),
                Constraint::Length(PR),
                Constraint::Length(WHEN),
                Constraint::Length(WHEN),
            ],
            vec![
                "", "Agent", "Stage", "Model", "Worktree", "Doing", "PR", "Started", "Active",
            ],
        ),
        Tier::Mid => (
            vec![
                Constraint::Length(DOT),
                Constraint::Length(name_w),
                Constraint::Length(STAGE),
                Constraint::Length(model_w),
                Constraint::Length(place_w),
                Constraint::Fill(1),
                Constraint::Length(WHEN),
                Constraint::Length(WHEN),
            ],
            vec![
                "", "Agent", "Stage", "Model", "Worktree", "Doing", "Started", "Active",
            ],
        ),
        Tier::Narrow => (
            vec![
                Constraint::Length(DOT),
                Constraint::Length(name_w),
                Constraint::Length(STAGE),
                Constraint::Length(model_w),
                Constraint::Fill(1),
                Constraint::Length(WHEN),
            ],
            vec!["", "Agent", "Stage", "Model", "Worktree", "Active"],
        ),
        Tier::Tiny => (
            vec![
                Constraint::Length(DOT),
                Constraint::Length(name_w),
                Constraint::Length(STAGE),
                Constraint::Fill(1),
                Constraint::Length(WHEN),
            ],
            vec!["", "Agent", "Stage", "Worktree", "Active"],
        ),
    };
    // Width left for the flexible "Doing" column, so it can end in an ellipsis
    // instead of being clipped mid-word.
    let fixed: u16 = widths
        .iter()
        .map(|c| match c {
            Constraint::Length(n) => *n,
            _ => 0,
        })
        .sum();
    let doing_w = inner_w.saturating_sub(fixed + GAP * (widths.len() as u16 - 1)) as usize;

    let wide = matches!(t, Tier::Wide | Tier::Mid);
    let body: Vec<Row> = jobs
        .iter()
        .zip(models)
        .map(|(j, model)| {
            let stage = j.stage();
            let color = theme.agent(stage);
            let over = stage.is_finished() || stage == AgentStage::NoAgent;
            let waited = j.updated_at.map(|u| now - u).unwrap_or(0);

            // Which tool the agent is (✻ Claude Code, ◎ Codex, ✕ Grok); the
            // badge fades once the agent is finished.
            let (dot, tool_color) = match j.kind {
                JobKind::Orphan => ("○", theme.dim),
                _ => theme.tool_badge(j.tool),
            };
            let dot_color = if over { theme.dim } else { tool_color };
            let name_style = if over {
                theme.dim_style()
            } else {
                Style::new().add_modifier(Modifier::BOLD)
            };
            let place_style = if j.worktree_gone {
                theme.dim_style().add_modifier(Modifier::CROSSED_OUT)
            } else if j.worktree_path.is_some() && !over {
                Style::new()
            } else {
                theme.dim_style()
            };
            let doing_style = match stage {
                AgentStage::NeedsYou => Style::new().fg(theme.warn),
                AgentStage::Failed => Style::new().fg(theme.err),
                _ if over => theme.dim_style(),
                _ => Style::new(),
            };
            // Fresh heartbeat = green; "working" but silent for 30 min = amber;
            // an agent that has kept you waiting 5+ min = amber.
            let active_style = match stage {
                AgentStage::Working if j.updated_at.is_some() && waited <= 120 => {
                    Style::new().fg(theme.ok)
                }
                AgentStage::Working if waited > 1800 => Style::new().fg(theme.warn),
                AgentStage::NeedsYou if waited > 300 => Style::new().fg(theme.warn),
                _ => theme.dim_style(),
            };

            let mut cells = vec![
                Cell::from(Span::styled(dot, Style::new().fg(dot_color))),
                Cell::from(Span::styled(
                    ellipsize(&j.name, name_w as usize),
                    name_style,
                )),
                Cell::from(Span::styled(stage.label(), Style::new().fg(color))),
            ];
            if t != Tier::Tiny {
                let model_style = if over {
                    theme.dim_style()
                } else {
                    Style::new()
                };
                cells.push(Cell::from(Span::styled(
                    ellipsize(&model, model_w as usize),
                    model_style,
                )));
            }
            cells.push(Cell::from(Span::styled(
                ellipsize(&j.place, place_w.max(8) as usize),
                place_style,
            )));
            if wide {
                cells.push(Cell::from(Span::styled(
                    ellipsize(&j.doing(), doing_w),
                    doing_style,
                )));
            }
            if t == Tier::Wide {
                cells.push(Cell::from(Span::styled(
                    ellipsize(&pr_text(&j.prs), PR as usize),
                    Style::new().fg(theme.accent),
                )));
            }
            if wide {
                cells.push(Cell::from(Span::styled(
                    ago(now, j.created_at),
                    theme.dim_style(),
                )));
            }
            cells.push(Cell::from(Span::styled(
                ago(now, j.updated_at),
                active_style,
            )));
            Row::new(cells)
        })
        .collect();

    let table = Table::new(body, widths)
        .header(Row::new(header).style(theme.header()))
        .column_spacing(GAP)
        .block(block)
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));

    f.render_stateful_widget(table, area, state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    fn draw(jobs: &[Job], w: u16, now: i64) -> String {
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        let mut st = TableState::default();
        let theme = Theme::default();
        term.draw(|f| render(f, f.area(), jobs, &theme, true, &mut st, now))
            .unwrap();
        // One string per screen row, so assertions can't match across a wrap.
        let buf = term.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn job(name: &str, state: &str) -> Job {
        Job {
            id: "i".into(),
            name: name.into(),
            state: state.into(),
            tempo: "active".into(),
            detail: "running the test suite".into(),
            worktree_path: Some("/r/.claude/worktrees/demo".into()),
            place: "demo".into(),
            model: "claude-opus-5-5".into(),
            prs: vec!["41".into(), "43".into()],
            created_at: Some(1_000 - 7200),
            updated_at: Some(1_000 - 90),
            ..Default::default()
        }
    }

    #[test]
    fn wide_row_shows_who_where_what_and_when() {
        let s = draw(&[job("MyAgent", "working")], 140, 1_000);
        for want in [
            "MyAgent",
            "working",
            "opus 5.5",
            "demo",
            "running the test suite",
            "#43 +1",
            "2h ago",
            "1m ago",
        ] {
            assert!(s.contains(want), "expected {want:?} in:\n{s}");
        }
        for header in [
            "Agent", "Stage", "Model", "Worktree", "Doing", "PR", "Started", "Active",
        ] {
            assert!(s.contains(header), "expected header {header:?}");
        }
    }

    #[test]
    fn title_counts_agents_by_stage() {
        let mut blocked = job("B", "blocked");
        blocked.needs = "pick a router".into();
        let jobs = [
            blocked,
            job("W1", "working"),
            job("W2", "working"),
            job("D", "done"),
        ];
        let s = draw(&jobs, 140, 1_000);
        assert!(s.contains("1 needs you"), "{s}");
        assert!(s.contains("2 working"));
        assert!(s.contains("1 done"));
        // A blocked agent says what it needs rather than what it was doing.
        assert!(s.contains("needs: pick a router"));
    }

    #[test]
    fn narrow_keeps_identity_stage_and_recency() {
        let s = draw(&[job("MyAgent", "working")], 72, 1_000);
        assert!(s.contains("MyAgent") && s.contains("working") && s.contains("demo"));
        assert!(s.contains("1m ago") && s.contains("opus 5.5"));
        assert!(!s.contains("Doing") && !s.contains("Started"));
    }

    #[test]
    fn each_agent_shows_its_own_model() {
        let mut fable = job("Fable", "working");
        fable.model = "claude-fable-5-2".into();
        // No transcript yet: the launch alias is all we know.
        let mut alias = job("Alias", "working");
        alias.model = "sonnet".into();
        let mut unknown = job("Unknown", "working");
        unknown.model = String::new();
        let s = draw(&[job("Opus", "working"), fable, alias, unknown], 140, 1_000);
        let row = |name: &str| s.lines().find(|l| l.contains(name)).unwrap().to_string();
        assert!(row("Opus").contains("opus 5.5"));
        assert!(row("Fable").contains("fable 5.2"));
        assert!(row("Alias").contains("sonnet"));
        assert!(!row("Unknown").contains("5."));
    }

    #[test]
    fn tiny_width_drops_the_model_column() {
        let s = draw(&[job("MyAgent", "working")], 60, 1_000);
        assert!(s.contains("MyAgent") && s.contains("working") && s.contains("1m ago"));
        assert!(!s.contains("Model") && !s.contains("opus"));
    }

    #[test]
    fn long_doing_text_is_ellipsized_not_wrapped() {
        let mut j = job("A", "working");
        j.detail = "x".repeat(400);
        let s = draw(&[j], 140, 1_000);
        assert!(s.contains('…'));
        assert!(s.contains("1m ago")); // the trailing columns survive
    }

    #[test]
    fn empty_state_explains_itself() {
        let s = draw(&[], 100, 0);
        assert!(s.contains("no agents here"));
    }

    #[test]
    fn each_row_is_badged_with_its_tool() {
        use crate::collect::jobs::Tool;
        let mut codex = job("Codexer", "working");
        codex.tool = Tool::Codex;
        let mut grok = job("Groker", "working");
        grok.tool = Tool::Grok;
        let mut orphan = job("left-behind", "no agent");
        orphan.kind = JobKind::Orphan;
        let s = draw(
            &[job("Clauder", "working"), codex, grok, orphan],
            140,
            1_000,
        );
        let row = |name: &str| s.lines().find(|l| l.contains(name)).unwrap().to_string();
        assert!(row("Clauder").contains('✻'));
        assert!(row("Codexer").contains('◎'));
        assert!(row("Groker").contains('✕'));
        assert!(row("left-behind").contains('○') && s.contains("no agent"));
    }
}

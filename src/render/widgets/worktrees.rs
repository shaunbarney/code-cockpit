//! Worktrees widget: every worktree, the stage it's at, who's on it, and when
//! anything last happened there.

use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Padding, Paragraph, Row, Table, TableState,
};
use ratatui::Frame;

use crate::collect::git::{RowKind, Stage, Worktree};
use crate::theme::Theme;
use crate::util::{ago, ellipsize};

/// Column set, chosen from the widget's inner width.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Tier {
    /// `● Worktree Stage Agent Active`
    Narrow,
    /// Adds `Created in` (which tool made it) and `Ahead Dirty`.
    Small,
    /// Adds `Committed Uncommitted`.
    Mid,
    /// Adds `Branch` (the folder and branch names often differ).
    Wide,
}

fn tier(inner_w: u16) -> Tier {
    match inner_w {
        144.. => Tier::Wide,
        113..=143 => Tier::Mid,
        89..=112 => Tier::Small,
        _ => Tier::Narrow,
    }
}

/// A `+A/-D` churn span, or a dim em-dash when there's nothing to show.
fn churn(pair: (u32, u32), show: bool, theme: &Theme) -> Span<'static> {
    if !show {
        return Span::styled("—", theme.dim_style());
    }
    Span::styled(
        format!("+{}/-{}", pair.0, pair.1),
        Style::new().fg(theme.ok),
    )
}

/// `" Worktrees · 1 needs you · 3 working · 3 stale · 1 merged "`.
fn title(rows: &[Worktree], theme: &Theme, hidden: usize) -> Line<'static> {
    let mut spans = vec![Span::styled(
        " Worktrees ",
        Style::new().add_modifier(Modifier::BOLD),
    )];
    let stages = [
        Stage::NeedsYou,
        Stage::Working,
        Stage::Review,
        Stage::Parked,
        Stage::Stale,
        Stage::Merged,
        Stage::Empty,
    ];
    for stage in stages {
        let n = rows.iter().filter(|r| r.stage == stage).count();
        if n > 0 {
            let label = if stage == Stage::NeedsYou && n > 1 {
                "need you"
            } else {
                stage.label()
            };
            spans.push(Span::styled("· ", theme.dim_style()));
            spans.push(Span::styled(
                format!("{n} {label} "),
                Style::new().fg(theme.stage(stage)),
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

/// `"OpenCode"` / `"OpenCode +1"` / `"—"`.
fn agent_text(r: &Worktree) -> String {
    match r.agents.as_slice() {
        [] => "—".to_string(),
        [one] => one.name.clone(),
        [first, rest @ ..] => format!("{} +{}", first.name, rest.len()),
    }
}

/// Render the Worktrees table into `area`. `now` is epoch seconds; `loaded`
/// is false until the first git scan has been published.
#[allow(clippy::too_many_arguments)]
pub fn render(
    f: &mut Frame,
    area: Rect,
    rows: &[Worktree],
    theme: &Theme,
    focused: bool,
    state: &mut TableState,
    now: i64,
    loaded: bool,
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
            rows,
            theme,
            // Rows that don't fit below the fold (borders + header = 3).
            rows.len()
                .saturating_sub((area.height as usize).saturating_sub(3)),
        ))
        .border_style(border_style)
        .padding(Padding::horizontal(1));

    if rows.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(
                if loaded {
                    "no worktrees besides the main checkout"
                } else {
                    "reading worktrees…"
                },
                theme.dim_style(),
            ))
            .block(block),
            area,
        );
        return;
    }

    // Borders plus a column of padding on each side.
    let t = tier(area.width.saturating_sub(4));
    let agent_cap = if t == Tier::Narrow { 14 } else { 20 };
    let agent_w = rows
        .iter()
        .map(|r| agent_text(r).chars().count())
        .max()
        .unwrap_or(5)
        .clamp(5, agent_cap) as u16;
    let name_w = rows
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(8)
        .clamp(8, 28) as u16;

    const DOT: u16 = 2;
    const STAGE: u16 = 9;
    const NUM: u16 = 5;
    const CHURN: u16 = 11;
    const WHEN: u16 = 8;
    const CREATED: u16 = 13;
    // One flexible column soaks up the slack: the branch when there's room to
    // show it, otherwise the worktree name.
    let mut widths = vec![Constraint::Length(DOT)];
    let mut header = vec![""];
    let mut col = |c: Constraint, h: &'static str| {
        widths.push(c);
        header.push(h);
    };
    if t == Tier::Wide {
        col(Constraint::Length(name_w), "Worktree");
    } else {
        col(Constraint::Fill(1), "Worktree");
    }
    col(Constraint::Length(STAGE), "Stage");
    col(Constraint::Length(agent_w), "Agent");
    if t >= Tier::Small {
        col(Constraint::Length(CREATED), "Created in");
    }
    if t == Tier::Wide {
        col(Constraint::Fill(1), "Branch");
    }
    if t >= Tier::Small {
        col(Constraint::Length(NUM), "Ahead");
        col(Constraint::Length(NUM), "Dirty");
    }
    if t >= Tier::Mid {
        col(Constraint::Length(CHURN), "Committed");
        col(Constraint::Length(CHURN), "Uncommitted");
    }
    col(Constraint::Length(WHEN), "Active");
    // What the flexible Branch column ends up with, so it can end in an ellipsis.
    let fixed: u16 = widths
        .iter()
        .map(|c| match c {
            Constraint::Length(n) => *n,
            _ => 0,
        })
        .sum();
    let inner_w = area.width.saturating_sub(4);
    let branch_w = inner_w.saturating_sub(fixed + 2 * (widths.len() as u16 - 1)) as usize;

    let body: Vec<Row> = rows
        .iter()
        .map(|r| {
            let color = theme.stage(r.stage);
            let dead = r.stage.is_dead();
            // Dead worktrees recede; everything still in play is bold.
            let name_style = if dead {
                theme.dim_style()
            } else {
                Style::new().add_modifier(Modifier::BOLD)
            };
            let agent_style = match r.agents.first() {
                Some(a) => Style::new().fg(theme.agent(a.stage)),
                None => theme.dim_style(),
            };
            let count = |n: u32, on: Style| {
                Span::styled(n.to_string(), if n > 0 { on } else { theme.dim_style() })
            };
            let fresh = r.last_active.is_some_and(|t| now - t <= 120);
            let active_style = if fresh && !dead {
                Style::new().fg(theme.ok)
            } else {
                theme.dim_style()
            };

            let mut cells = vec![
                Cell::from(Span::styled("●", Style::new().fg(color))),
                Cell::from(Span::styled(
                    if t == Tier::Wide {
                        ellipsize(&r.name, name_w as usize)
                    } else {
                        r.name.clone()
                    },
                    name_style,
                )),
                Cell::from(Span::styled(r.stage.label(), Style::new().fg(color))),
                Cell::from(Span::styled(
                    ellipsize(&agent_text(r), agent_w as usize),
                    agent_style,
                )),
            ];
            if t >= Tier::Small {
                cells.push(Cell::from(if r.created_in.is_empty() {
                    Span::styled("—", theme.dim_style())
                } else {
                    // `✻ Claude Code`, in the tool's colour (faded once dead).
                    let glyph = match r.created_in.as_str() {
                        "Claude Code" => "✻",
                        "Codex" => "◎",
                        _ => "✕",
                    };
                    Span::styled(
                        format!("{glyph} {}", r.created_in),
                        if dead {
                            theme.dim_style()
                        } else {
                            Style::new().fg(theme.created_in(&r.created_in))
                        },
                    )
                }));
            }
            if t == Tier::Wide {
                cells.push(Cell::from(Span::styled(
                    ellipsize(&r.branch, branch_w),
                    theme.dim_style(),
                )));
            }
            // Main / outside-checkout rows carry no git counts.
            let counted = r.kind == RowKind::Worktree;
            let dash = || Cell::from(Span::styled("—", theme.dim_style()));
            if t >= Tier::Small {
                if counted {
                    cells.push(Cell::from(count(r.ahead, Style::new())));
                    cells.push(Cell::from(count(r.dirty, Style::new().fg(theme.warn))));
                } else {
                    cells.extend([dash(), dash()]);
                }
            }
            if t >= Tier::Mid {
                if counted {
                    cells.push(Cell::from(churn(r.committed, r.ahead > 0, theme)));
                    cells.push(Cell::from(churn(r.uncommitted, r.dirty > 0, theme)));
                } else {
                    cells.extend([dash(), dash()]);
                }
            }
            cells.push(Cell::from(Span::styled(
                ago(now, r.last_active),
                active_style,
            )));
            Row::new(cells)
        })
        .collect();

    let table = Table::new(body, widths)
        .header(Row::new(header).style(theme.header()))
        .column_spacing(2)
        .block(block)
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));

    f.render_stateful_widget(table, area, state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::git::AgentRef;
    use crate::collect::jobs::AgentStage;
    use ratatui::{backend::TestBackend, Terminal};

    fn draw(rows: &[Worktree], w: u16, now: i64) -> String {
        let mut term = Terminal::new(TestBackend::new(w, 12)).unwrap();
        let mut st = TableState::default();
        let theme = Theme::default();
        term.draw(|f| render(f, f.area(), rows, &theme, true, &mut st, now, true))
            .unwrap();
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

    fn wt(name: &str, stage: Stage, agents: &[(&str, AgentStage)]) -> Worktree {
        Worktree {
            name: name.into(),
            branch: format!("feat/{name}-branch"),
            ahead: 4,
            dirty: 2,
            committed: (120, 30),
            uncommitted: (8, 1),
            stage,
            last_active: Some(1_000 - 600),
            agents: agents
                .iter()
                .map(|(n, s)| AgentRef {
                    name: n.to_string(),
                    stage: *s,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn row_shows_stage_agent_and_last_activity() {
        let rows = [wt(
            "opencode-parity",
            Stage::Working,
            &[("OpenCode", AgentStage::Working)],
        )];
        let s = draw(&rows, 150, 1_000);
        for want in [
            "opencode-parity",
            "working",
            "OpenCode",
            "+120/-30",
            "+8/-1",
            "10m ago",
        ] {
            assert!(s.contains(want), "expected {want:?} in:\n{s}");
        }
        for header in ["Stage", "Agent", "Ahead", "Committed", "Active"] {
            assert!(s.contains(header), "expected header {header:?}");
        }
        // 148 inner columns is wide enough to also name the branch.
        assert!(s.contains("Branch") && s.contains("feat/opencode-parity-branch"));
    }

    #[test]
    fn columns_drop_out_as_the_widget_narrows() {
        let rows = [wt("x", Stage::Parked, &[])];
        let mid = draw(&rows, 130, 1_000);
        assert!(mid.contains("Committed") && !mid.contains("Branch"));
        let small = draw(&rows, 100, 1_000);
        assert!(small.contains("Ahead") && !small.contains("Committed"));
        for s in [&mid, &small] {
            assert!(s.contains("parked") && s.contains("10m ago"));
            assert!(s.contains("Created in"));
        }
        let narrow = draw(&rows, 80, 1_000);
        assert!(!narrow.contains("Created in") && narrow.contains("parked"));
    }

    #[test]
    fn created_in_names_the_tool_that_made_each_worktree() {
        let mut claude = wt("claude-wt", Stage::Working, &[("A", AgentStage::Working)]);
        claude.created_in = "Claude Code".into();
        let mut codex = wt("codex-wt", Stage::Working, &[("B", AgentStage::Working)]);
        codex.created_in = "Codex".into();
        let mut grok = wt("grok-wt", Stage::Review, &[("C", AgentStage::Idle)]);
        grok.created_in = "Grok Build".into();
        let by_hand = wt("manual", Stage::Parked, &[]);
        let s = draw(&[claude, codex, grok, by_hand], 160, 1_000);
        let row = |name: &str| s.lines().find(|l| l.contains(name)).unwrap().to_string();
        assert!(row("claude-wt").contains("Claude Code"));
        assert!(row("codex-wt").contains("Codex"));
        assert!(row("grok-wt").contains("Grok Build"));
        assert!(row("manual").contains('—'));
    }

    #[test]
    fn title_summarises_stages_and_orphans_show_a_dash() {
        let rows = [
            wt("a", Stage::NeedsYou, &[("A", AgentStage::NeedsYou)]),
            wt("b", Stage::Stale, &[]),
            wt("c", Stage::Stale, &[]),
            wt("d", Stage::Merged, &[]),
        ];
        let s = draw(&rows, 130, 1_000);
        assert!(s.contains("1 needs you"), "{s}");
        assert!(s.contains("2 stale"));
        assert!(s.contains("1 merged"));
        assert!(s.contains("—"));
    }

    #[test]
    fn shared_worktree_counts_the_extra_agents() {
        let rows = [wt(
            "x",
            Stage::NeedsYou,
            &[
                ("Lead", AgentStage::NeedsYou),
                ("Other", AgentStage::Working),
            ],
        )];
        assert!(draw(&rows, 130, 1_000).contains("Lead +1"));
    }

    #[test]
    fn narrow_keeps_stage_agent_and_recency() {
        let rows = [wt("x", Stage::Review, &[("Done", AgentStage::Done)])];
        let s = draw(&rows, 72, 1_000);
        assert!(s.contains("review") && s.contains("Done") && s.contains("10m ago"));
        assert!(!s.contains("Committed") && !s.contains("Ahead"));
    }

    #[test]
    fn empty_state_explains_itself() {
        assert!(draw(&[], 100, 0).contains("no worktrees"));
    }

    #[test]
    fn before_the_first_scan_it_says_loading_not_none() {
        let mut term = Terminal::new(TestBackend::new(100, 6)).unwrap();
        let mut st = TableState::default();
        let theme = Theme::default();
        term.draw(|f| render(f, f.area(), &[], &theme, true, &mut st, 0, false))
            .unwrap();
        let s: String = term
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(s.contains("reading worktrees"));
        assert!(!s.contains("no worktrees"));
    }
}

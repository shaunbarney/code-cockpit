//! The Overview widget: one table of agents, worktrees, branches and PRs,
//! grouped by what each needs from you. Rows come from `collect::overview`.
//!
//! Drawn line by line rather than with `Table` so the group headings aren't
//! squeezed into a column.

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph, TableState};
use ratatui::Frame;

use crate::collect::overview::{Item, Lane, RowStage};
use crate::collect::prs::PrState;
use crate::theme::Theme;
use crate::util::{ago, ellipsize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
    Badge,
    Agent,
    Stage,
    Worktree,
    Branch,
    Pr,
    CreatedIn,
    Model,
    Changes,
    Active,
}

/// The columns and their widths for an inner width of `w`, plus the gap between
/// them. Narrow screens shorten `Created in` to the tool's glyph and drop
/// `Model` and `Changes`; only very narrow ones lose `Branch`.
fn columns(w: usize, items: &[Item]) -> (Vec<(Col, usize)>, usize) {
    let compact = w < 120;
    let gap = if compact { 1 } else { 2 };
    let longest = |get: fn(&Item) -> &str, lo: usize, hi: usize| {
        items
            .iter()
            .map(|i| get(i).chars().count())
            .max()
            .unwrap_or(lo)
            .clamp(lo, hi)
    };
    let agent = longest(|i| &i.agent, 8, if compact { 18 } else { 22 });
    let mut cols = vec![
        (Col::Badge, 1),
        (Col::Agent, agent),
        (Col::Stage, 9),
        (Col::Worktree, 0),
        (Col::Branch, 0),
        (Col::Pr, 14),
        (Col::CreatedIn, if compact { 2 } else { 13 }),
    ];
    if w >= 150 {
        cols.push((Col::Model, longest(|i| &i.model, 5, 12)));
    }
    if w >= 170 {
        cols.push((Col::Changes, 9));
    }
    cols.push((Col::Active, if compact { 6 } else { 8 }));

    let fixed: usize = cols.iter().map(|c| c.1).sum::<usize>() + gap * (cols.len() - 1);
    let spare = w.saturating_sub(fixed);
    // Worktree takes what its names need, up to half; Branch gets the rest.
    let (tree, branch) = if spare < 22 {
        (spare + gap, 0)
    } else {
        let tree = longest(|i| &i.worktree, 8, 30).min(spare / 2);
        (tree, spare - tree)
    };
    for c in &mut cols {
        match c.0 {
            Col::Worktree => c.1 = tree,
            Col::Branch => c.1 = branch,
            _ => {}
        }
    }
    cols.retain(|c| c.1 > 0);
    (cols, gap)
}

fn header(col: Col, width: usize) -> &'static str {
    match col {
        Col::Badge => "",
        Col::Agent => "Agent",
        Col::Stage => "Stage",
        Col::Worktree => "Worktree",
        Col::Branch => "Branch",
        Col::Pr => "PR",
        Col::CreatedIn if width < 10 => "By",
        Col::CreatedIn => "Created in",
        Col::Model => "Model",
        Col::Changes => "Changes",
        Col::Active => "Active",
    }
}

fn glyph_for(created_in: &str) -> &'static str {
    match created_in {
        "Claude Code" => "✻",
        "Codex" => "◎",
        _ => "✕",
    }
}

fn lane_color(lane: Lane, theme: &Theme) -> Color {
    match lane {
        Lane::NeedsYou => theme.warn,
        Lane::Ready | Lane::Working => theme.ok,
        Lane::PrOpen | Lane::Review => theme.accent,
        Lane::Unattended => theme.err,
        Lane::Finished => theme.dim,
    }
}

/// One cell's text and style.
fn cell(i: &Item, col: Col, width: usize, theme: &Theme, now: i64) -> (String, Style) {
    let over = i.lane == Lane::Finished;
    let dim = theme.dim_style();
    let quiet = |s: Style| if over { dim } else { s };
    // "Nothing here" is a faint dot, so it doesn't compete with real values.
    let none = || ("·".to_string(), Style::new().fg(theme.faint));
    match col {
        Col::Badge => match i.tool {
            Some(t) => {
                let (g, c) = theme.tool_badge(t);
                (g.to_string(), quiet(Style::new().fg(c)))
            }
            None => ("○".to_string(), Style::new().fg(theme.faint)),
        },
        Col::Agent if i.agent.is_empty() => ("no agent".to_string(), Style::new().fg(theme.faint)),
        Col::Agent => (
            i.agent.clone(),
            quiet(Style::new().add_modifier(Modifier::BOLD)),
        ),
        Col::Stage => {
            let color = match i.stage {
                RowStage::Agent(s) => theme.agent(s),
                RowStage::Tree(s) => theme.stage(s),
                RowStage::PrOnly => theme.accent,
            };
            (i.stage.label().to_string(), quiet(Style::new().fg(color)))
        }
        Col::Worktree if i.worktree.is_empty() => ("not checked out".to_string(), dim),
        Col::Worktree if i.gone => (i.worktree.clone(), dim.add_modifier(Modifier::CROSSED_OUT)),
        Col::Worktree => (i.worktree.clone(), quiet(Style::new())),
        Col::Branch if i.branch.is_empty() => none(),
        Col::Branch => (i.branch.clone(), dim),
        Col::Pr => match (&i.pr, &i.linked_pr) {
            (Some(p), _) => {
                let style = Style::new().fg(theme.pr(p.state));
                (
                    format!("#{} {}", p.number, p.state.label()),
                    if p.state == PrState::Ready {
                        style.add_modifier(Modifier::BOLD)
                    } else {
                        style
                    },
                )
            }
            (None, Some(n)) => (n.clone(), dim),
            (None, None) => none(),
        },
        Col::CreatedIn if i.created_in.is_empty() => none(),
        Col::CreatedIn => {
            let g = glyph_for(&i.created_in);
            let text = if width < 10 {
                g.to_string()
            } else {
                format!("{g} {}", i.created_in)
            };
            (
                text,
                quiet(Style::new().fg(theme.created_in(&i.created_in))),
            )
        }
        Col::Model if i.model.is_empty() => none(),
        Col::Model => (i.model.clone(), quiet(Style::new())),
        Col::Changes => match i.changes {
            Some((ahead, dirty)) if ahead > 0 || dirty > 0 => {
                let mut parts = Vec::new();
                if ahead > 0 {
                    parts.push(format!("↑{ahead}"));
                }
                if dirty > 0 {
                    parts.push(format!("~{dirty}"));
                }
                let style = if dirty > 0 {
                    Style::new().fg(theme.warn)
                } else {
                    Style::new()
                };
                (parts.join(" "), quiet(style))
            }
            _ => none(),
        },
        Col::Active if i.active.is_none() => none(),
        Col::Active => {
            let fresh = i.active.is_some_and(|t| now - t <= 120);
            let text = ago(now, i.active);
            let text = if width < 8 {
                text.trim_end_matches(" ago").to_string()
            } else {
                text
            };
            (
                text,
                if fresh {
                    Style::new().fg(theme.ok)
                } else {
                    dim
                },
            )
        }
    }
}

/// Lay `cells` out in their columns, padded to the full width.
fn row_line(
    cells: Vec<(String, Style)>,
    cols: &[(Col, usize)],
    gap: usize,
    w: usize,
) -> Line<'static> {
    let mut spans = Vec::new();
    let mut used = 0;
    for (n, ((text, style), (_, width))) in cells.into_iter().zip(cols).enumerate() {
        if n > 0 {
            spans.push(Span::raw(" ".repeat(gap)));
            used += gap;
        }
        let text = ellipsize(&text, *width);
        let pad = width.saturating_sub(text.chars().count());
        spans.push(Span::styled(text, style));
        spans.push(Span::raw(" ".repeat(pad)));
        used += width;
    }
    spans.push(Span::raw(" ".repeat(w.saturating_sub(used))));
    Line::from(spans)
}

/// Columns kept clear at the left of each row for the selection marker.
const MARGIN: usize = 2;

/// `● Needs you  2   an agent is waiting on your answer`.
fn heading(lane: Lane, total: usize, theme: &Theme) -> Line<'static> {
    let color = lane_color(lane, theme);
    Line::from(vec![
        Span::styled("● ", Style::new().fg(color)),
        Span::styled(
            lane.label(),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {total}"), theme.dim_style()),
        Span::styled(format!("   {}", lane.hint()), Style::new().fg(theme.faint)),
    ])
}

/// `" Overview · 9 agents · 12 worktrees · 3 open PRs "`.
fn title(items: &[Item], theme: &Theme, hidden: usize) -> Line<'static> {
    let agents = items.iter().filter(|i| i.job.is_some()).count();
    let mut trees: Vec<usize> = items.iter().filter_map(|i| i.wt).collect();
    trees.sort_unstable();
    trees.dedup();
    let prs = items.iter().filter(|i| i.pr.is_some()).count();
    let count = |n: usize, one: &str| format!("{n} {one}{} ", if n == 1 { "" } else { "s" });
    let sep = || Span::styled("· ", Style::new().fg(theme.faint));
    let mut spans = vec![Span::styled(" Overview ", theme.title())];
    for (n, what) in [
        (agents, "agent"),
        (trees.len(), "worktree"),
        (prs, "open PR"),
    ] {
        spans.push(sep());
        spans.push(Span::styled(count(n, what), theme.dim_style()));
    }
    if hidden > 0 {
        spans.push(sep());
        spans.push(Span::styled(
            format!("↓ {hidden} more "),
            Style::new().fg(theme.warn),
        ));
    }
    Line::from(spans)
}

/// Draw the overview. Returns `(screen row, item index)` for each item drawn,
/// for mouse clicks.
#[allow(clippy::too_many_arguments)]
pub fn render(
    f: &mut Frame,
    area: Rect,
    items: &[Item],
    theme: &Theme,
    state: &mut TableState,
    now: i64,
    loaded: bool,
) -> Vec<(u16, usize)> {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        // It's the only widget on screen: a loud focus border adds nothing.
        .border_style(Style::new().fg(theme.border))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    if items.is_empty() {
        let hint = if loaded {
            "no agents, worktrees or open PRs yet"
        } else {
            "reading agents and worktrees…"
        };
        f.render_widget(
            Paragraph::new(Span::styled(hint, theme.dim_style()))
                .block(block.title(title(items, theme, 0))),
            area,
        );
        return Vec::new();
    }
    let selected = state.selected().unwrap_or(0).min(items.len() - 1);
    state.select(Some(selected));

    let w = (inner.width as usize).saturating_sub(MARGIN);
    let (cols, gap) = columns(w, items);
    let margin = |line: &mut Line<'static>, marker: Span<'static>| line.spans.insert(0, marker);

    // Headings and rows, each tagged with the item it shows.
    let mut lines: Vec<(Line, Option<usize>)> = Vec::new();
    let mut lane = None;
    for (n, i) in items.iter().enumerate() {
        if lane != Some(i.lane) {
            lane = Some(i.lane);
            let total = items.iter().filter(|x| x.lane == i.lane).count();
            // A blank line sets each group apart.
            lines.push((Line::default(), None));
            lines.push((heading(i.lane, total, theme), None));
        }
        let cells = cols
            .iter()
            .map(|&(c, width)| cell(i, c, width, theme, now))
            .collect();
        let mut line = row_line(cells, &cols, gap, w);
        if n == selected {
            // Muted text needs a lift on the tinted bar.
            for span in &mut line.spans {
                if matches!(span.style.fg, Some(c) if c == theme.dim || c == theme.faint) {
                    span.style.fg = Some(theme.dim_selected);
                }
            }
            margin(&mut line, Span::styled("▌ ", Style::new().fg(theme.accent)));
            line = line.style(theme.selection());
        } else {
            margin(&mut line, Span::raw("  "));
        }
        lines.push((line, Some(n)));
    }

    // Scroll just enough to keep the selection (and its heading) in view.
    let view = inner.height.saturating_sub(1) as usize;
    let at = lines
        .iter()
        .position(|l| l.1 == Some(selected))
        .unwrap_or(0);
    let top = if at > 0 && lines[at - 1].1.is_none() {
        at - 1
    } else {
        at
    };
    let mut offset = state.offset().min(top);
    if view > 0 && at >= offset + view {
        offset = at + 1 - view;
    }
    offset = offset.min(lines.len().saturating_sub(view));
    *state.offset_mut() = offset;

    let hidden = lines
        .iter()
        .skip(offset + view)
        .filter(|l| l.1.is_some())
        .count();
    f.render_widget(block.title(title(items, theme, hidden)), area);
    if inner.height == 0 {
        return Vec::new();
    }
    let head = cols
        .iter()
        .map(|&(c, width)| (header(c, width).to_string(), theme.dim_style()))
        .collect();
    let mut head = row_line(head, &cols, gap, w);
    margin(&mut head, Span::raw("  "));
    let mut shown = vec![head];
    let mut hits = Vec::new();
    for (row, (line, item)) in lines.into_iter().skip(offset).take(view).enumerate() {
        if let Some(n) = item {
            hits.push((inner.y + 1 + row as u16, n));
        }
        shown.push(line);
    }
    f.render_widget(Paragraph::new(shown), inner);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::git::{Stage, Worktree};
    use crate::collect::jobs::Job;
    use crate::collect::overview::build;
    use crate::collect::prs::Pr;
    use ratatui::{backend::TestBackend, Terminal};

    fn items() -> Vec<Item> {
        let wt = Worktree {
            name: "auth-refactor".into(),
            path: "/r/auth-refactor".into(),
            branch: "feat/auth".into(),
            created_in: "Claude Code".into(),
            stage: Stage::Review,
            pr: Some(Pr {
                number: 57,
                state: PrState::Ready,
            }),
            ..Worktree::default()
        };
        let job = Job {
            name: "AuthAgent".into(),
            state: "done".into(),
            model: "claude-opus-5-5".into(),
            worktree_path: Some("/r/auth-refactor".into()),
            place: "auth-refactor".into(),
            updated_at: Some(940),
            ..Job::default()
        };
        let parked = Worktree {
            name: "spike".into(),
            branch: "spike/x".into(),
            stage: Stage::Parked,
            ..Worktree::default()
        };
        build(&[job], &[wt, parked], &[])
    }

    fn draw(items: &[Item], w: u16, h: u16, state: &mut TableState) -> (String, Vec<(u16, usize)>) {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        let theme = Theme::default();
        let mut hits = Vec::new();
        term.draw(|f| hits = render(f, f.area(), items, &theme, state, 1_000, true))
            .unwrap();
        let buf = term.backend().buffer();
        let text = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        (text, hits)
    }

    #[test]
    fn one_row_carries_agent_worktree_branch_pr_and_stage() {
        for width in [100, 140, 200] {
            let (s, _) = draw(&items(), width, 12, &mut TableState::default());
            let row = s.lines().find(|l| l.contains("AuthAgent")).unwrap();
            for part in ["review", "auth-refac", "feat/auth", "#57 ready", "1m"] {
                assert!(row.contains(part), "width {width}, {part:?}:\n{s}");
            }
            assert!(s.contains("● Ready to merge  1"), "{s}");
            assert!(s.contains("● Unattended  1"), "{s}");
        }
        let (wide, _) = draw(&items(), 200, 12, &mut TableState::default());
        assert!(wide.contains("✻ Claude Code") && wide.contains("opus 5.5"));
    }

    #[test]
    fn scrolls_to_the_selection_and_maps_clicks_to_rows() {
        let items = items();
        let mut state = TableState::default();
        let (_, hits) = draw(&items, 120, 12, &mut state);
        assert_eq!(hits.iter().map(|h| h.1).collect::<Vec<_>>(), vec![0, 1]);
        // Room for the header and one other line: selecting the second row
        // scrolls to it and reports what's hidden.
        state.select(Some(1));
        let (s, hits) = draw(&items, 120, 4, &mut state);
        assert!(s.contains("spike"), "{s}");
        assert_eq!(hits, vec![(2, 1)]);
    }
}

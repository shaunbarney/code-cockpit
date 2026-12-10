//! Vim-style `/` search: type to jump to the first match, `Enter` to keep it,
//! `n` / `N` to walk the others, `Esc` to cancel.
//!
//! On the dashboard it searches every table on screen; inside a detail view it
//! searches that view's lines (job timeline, diff, container logs, a worktree's
//! files). Case is "smart": a query with a capital in it is case-sensitive.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::app::{App, Detail, View};
use crate::util::model_label;
use crate::widget::WidgetKind;

/// A search in progress, or the last confirmed one.
#[derive(Debug, Default, Clone)]
pub struct Search {
    pub query: String,
    /// The `/` prompt is open and owns the keyboard.
    pub typing: bool,
    /// Where the cursor was when `/` was pressed.
    origin: Cursor,
}

/// Where the cursor is: the focused widget and its row, or a detail view's line.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Cursor {
    widget: Option<WidgetKind>,
    row: Option<usize>,
}

/// Smart-case substring test.
pub fn matches(text: &str, query: &str) -> bool {
    if query.is_empty() {
        false
    } else if query.chars().any(char::is_uppercase) {
        text.contains(query)
    } else {
        text.to_lowercase().contains(query)
    }
}

/// Everything an overview row shows, plus its group (so `/ready` works).
fn overview_text(i: &crate::collect::overview::Item) -> String {
    let pr =
        i.pr.as_ref()
            .map(|p| format!("#{} {}", p.number, p.state.label()))
            .or_else(|| i.linked_pr.clone())
            .unwrap_or_default();
    [
        i.agent.as_str(),
        i.stage.label(),
        &i.lane.label().to_lowercase(),
        &i.worktree,
        &i.branch,
        &pr,
        &i.created_in,
        i.tool.map_or("", |t| t.label()),
        &i.model,
    ]
    .join("  ")
}

/// The searchable text of each row of a table widget, in row order.
fn widget_rows(app: &App, kind: WidgetKind) -> Vec<String> {
    if kind == WidgetKind::Overview {
        return app.overview().iter().map(overview_text).collect();
    }
    let d = app.data.lock().unwrap();
    match kind {
        WidgetKind::Jobs => d
            .jobs
            .iter()
            .map(|j| {
                let prs: Vec<String> = j.prs.iter().map(|p| format!("#{p}")).collect();
                [
                    j.name.as_str(),
                    j.stage().label(),
                    &model_label(&j.model),
                    &j.model,
                    &j.place,
                    &j.doing(),
                    j.tool.label(),
                    &prs.join(" "),
                ]
                .join("  ")
            })
            .collect(),
        WidgetKind::Worktrees => d
            .worktrees
            .iter()
            .map(|w| {
                let agents: Vec<&str> = w.agents.iter().map(|a| a.name.as_str()).collect();
                let pr =
                    w.pr.as_ref()
                        .map(|p| format!("#{} {}", p.number, p.state.label()))
                        .unwrap_or_default();
                [
                    w.name.as_str(),
                    &pr,
                    w.stage.label(),
                    &agents.join(" "),
                    &w.created_in,
                    &w.branch,
                ]
                .join("  ")
            })
            .collect(),
        WidgetKind::Docker => d
            .containers
            .iter()
            .map(|c| format!("{}  {}  {}", c.name, c.status, c.ports.join(" ")))
            .collect(),
        WidgetKind::Ports => d
            .endpoints
            .iter()
            .map(|e| format!("{}  {}:{}", e.label, e.host, e.port))
            .collect(),
        WidgetKind::Repo => d
            .skills
            .iter()
            .map(|s| format!("{}  {}", s.name, s.source))
            .collect(),
        _ => Vec::new(),
    }
}

/// The searchable lines of the open detail view (empty if it has none).
pub fn detail_lines(app: &App) -> Vec<String> {
    match &app.view {
        View::Detail(Detail::Diff(dv)) => dv.lines.clone(),
        View::Detail(Detail::Container(_)) => app.container_logs.clone(),
        View::Detail(Detail::Job(i)) => {
            let Some(job) = app.data.lock().unwrap().jobs.get(*i).cloned() else {
                return Vec::new();
            };
            crate::collect::jobs::timeline_for(&job)
                .iter()
                .map(|e| format!("[{}] {} {}", e.state, e.detail, e.text))
                .collect()
        }
        View::Detail(Detail::Worktree) => app
            .wt_detail
            .as_ref()
            .map(|d| {
                d.uncommitted_files
                    .iter()
                    .chain(&d.committed_files)
                    .map(|f| f.path.clone())
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The tables a dashboard search walks, in screen order.
fn tables(app: &App) -> Vec<WidgetKind> {
    match app.view {
        View::Expanded(k) => vec![k],
        _ if app.rects.widgets.is_empty() => app.visible.clone(),
        _ => app.rects.widgets.iter().map(|(k, _)| *k).collect(),
    }
}

/// Every match as `(table index, row)`; detail views use table index 0.
fn hits(app: &App, query: &str) -> Vec<(usize, usize)> {
    let find = |t: usize, rows: Vec<String>| {
        rows.into_iter()
            .enumerate()
            .filter(|(_, text)| matches(text, query))
            .map(move |(r, _)| (t, r))
            .collect::<Vec<_>>()
    };
    if matches!(app.view, View::Detail(_)) {
        find(0, detail_lines(app))
    } else {
        tables(app)
            .into_iter()
            .enumerate()
            .flat_map(|(t, k)| find(t, widget_rows(app, k)))
            .collect()
    }
}

/// Detail views that move a highlighted row rather than scrolling text.
fn selects_rows(app: &App) -> bool {
    matches!(app.view, View::Detail(Detail::Worktree))
}

fn cursor(app: &App) -> Cursor {
    match app.view {
        View::Detail(_) => Cursor {
            widget: None,
            row: if selects_rows(app) {
                app.detail_table.selected()
            } else {
                Some(app.detail_scroll as usize)
            },
        },
        _ => Cursor {
            widget: Some(app.focus),
            row: app.ui.get(&app.focus).and_then(|u| u.table.selected()),
        },
    }
}

fn restore(app: &mut App, c: Cursor) {
    match c.widget {
        Some(k) => {
            app.focus = k;
            app.ui_mut(k).table.select(c.row);
        }
        None => set_detail_row(app, c.row.unwrap_or(0)),
    }
}

fn set_detail_row(app: &mut App, row: usize) {
    if selects_rows(app) {
        app.detail_table.select(Some(row));
    } else {
        app.detail_scroll = row.min(u16::MAX as usize) as u16;
    }
}

fn go(app: &mut App, hit: (usize, usize)) {
    if matches!(app.view, View::Detail(_)) {
        set_detail_row(app, hit.1);
    } else if let Some(&k) = tables(app).get(hit.0) {
        app.focus = k;
        app.ui_mut(k).table.select(Some(hit.1));
    }
}

/// A cursor as a comparable `(table index, row)`.
fn at(app: &App, c: Cursor) -> (usize, usize) {
    let t = c
        .widget
        .and_then(|k| tables(app).iter().position(|x| *x == k))
        .unwrap_or(0);
    (t, c.row.unwrap_or(0))
}

/// Open the `/` prompt, if this view has anything to search.
pub fn open(app: &mut App) {
    let searchable = match app.view {
        View::Detail(Detail::Diff(_))
        | View::Detail(Detail::Container(_))
        | View::Detail(Detail::Job(_))
        | View::Detail(Detail::Worktree) => true,
        View::Detail(_) => false,
        _ => true,
    };
    if searchable {
        app.search = Some(Search {
            query: String::new(),
            typing: true,
            origin: cursor(app),
        });
    }
}

/// A key typed into the open prompt.
pub fn type_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    let Some(mut s) = app.search.take() else {
        return;
    };
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    match code {
        KeyCode::Esc => return restore(app, s.origin),
        KeyCode::Char('c') if ctrl => return restore(app, s.origin),
        KeyCode::Enter => {
            if !s.query.is_empty() {
                s.typing = false;
                app.search = Some(s);
            }
            return;
        }
        // Backspace on an empty prompt closes it, as in vim.
        KeyCode::Backspace if s.query.is_empty() => return restore(app, s.origin),
        KeyCode::Backspace => {
            s.query.pop();
        }
        KeyCode::Char('u') if ctrl => s.query.clear(),
        KeyCode::Char('w') if ctrl => {
            let kept = s.query.trim_end();
            let cut = kept.rfind(' ').map(|i| i + 1).unwrap_or(0);
            s.query.truncate(cut);
        }
        KeyCode::Char(c) if !ctrl => s.query.push(c),
        // Arrows / Tab step through matches without leaving the prompt.
        KeyCode::Down | KeyCode::Tab => {
            app.search = Some(s);
            return step(app, true);
        }
        KeyCode::Up | KeyCode::BackTab => {
            app.search = Some(s);
            return step(app, false);
        }
        _ => {
            app.search = Some(s);
            return;
        }
    }
    // Incremental: jump to the first match at or after where we started.
    restore(app, s.origin);
    let found = hits(app, &s.query);
    let from = at(app, s.origin);
    if let Some(&hit) = found.iter().find(|h| **h >= from).or(found.first()) {
        go(app, hit);
    }
    app.search = Some(s);
}

/// `n` (forward) / `N` (back): move to the neighbouring match, wrapping.
pub fn step(app: &mut App, forward: bool) {
    let Some(query) = app.search.as_ref().map(|s| s.query.clone()) else {
        return;
    };
    let found = hits(app, &query);
    let from = at(app, cursor(app));
    let next = if forward {
        found.iter().find(|h| **h > from).or(found.first())
    } else {
        found.iter().rev().find(|h| **h < from).or(found.last())
    };
    if let Some(&hit) = next {
        go(app, hit);
    }
}

/// `(which match the cursor is on, 1-based or 0 if none, total matches)`.
pub fn count(app: &App) -> (usize, usize) {
    let Some(s) = app.search.as_ref() else {
        return (0, 0);
    };
    let found = hits(app, &s.query);
    let here = at(app, cursor(app));
    let n = found.iter().position(|h| *h == here).map_or(0, |i| i + 1);
    (n, found.len())
}

/// Paint every on-screen occurrence of `query` inside `area`.
pub fn highlight(buf: &mut Buffer, area: Rect, query: &str, style: Style) {
    let sensitive = query.chars().any(char::is_uppercase);
    let fold = |c: char| {
        if sensitive {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    };
    let needle: Vec<char> = query.chars().map(fold).collect();
    if needle.is_empty() {
        return;
    }
    for y in area.top()..area.bottom() {
        let row: Vec<char> = (area.left()..area.right())
            .map(|x| {
                buf.cell(Position::new(x, y))
                    .and_then(|c| c.symbol().chars().next())
                    .map_or(' ', fold)
            })
            .collect();
        for (i, window) in row.windows(needle.len()).enumerate() {
            if window == needle {
                for dx in 0..needle.len() {
                    let x = area.left() + (i + dx) as u16;
                    if let Some(cell) = buf.cell_mut(Position::new(x, y)) {
                        cell.set_style(style);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::git::Worktree;
    use crate::collect::jobs::Job;
    use crate::theme::Theme;

    fn app() -> App {
        let app = App::with_config(
            Theme::default(),
            crate::config::parse(r#"widgets = ["jobs", "worktrees"]"#),
            None,
        );
        {
            let mut d = app.data.lock().unwrap();
            d.jobs = ["AuthRefactor", "DocsRefresh", "FlakyTests"]
                .map(|n| Job {
                    name: n.into(),
                    ..Job::default()
                })
                .into();
            d.worktrees = ["onboarding", "auth-refactor"]
                .map(|n| Worktree {
                    name: n.into(),
                    ..Worktree::default()
                })
                .into();
        }
        app
    }

    fn typed(app: &mut App, text: &str) {
        open(app);
        for c in text.chars() {
            type_key(app, KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    fn here(app: &App) -> (WidgetKind, Option<usize>) {
        (app.focus, cursor(app).row)
    }

    #[test]
    fn smart_case() {
        assert!(matches("AuthRefactor", "auth"));
        assert!(matches("AuthRefactor", "Auth"));
        assert!(!matches("auth-refactor", "Auth"));
        assert!(!matches("anything", ""));
    }

    #[test]
    fn typing_jumps_and_n_walks_both_tables() {
        let mut app = app();
        typed(&mut app, "auth");
        assert_eq!(here(&app), (WidgetKind::Jobs, Some(0)));
        assert_eq!(count(&app), (1, 2));
        type_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        step(&mut app, true);
        assert_eq!(here(&app), (WidgetKind::Worktrees, Some(1)));
        step(&mut app, true); // wraps
        assert_eq!(here(&app), (WidgetKind::Jobs, Some(0)));
        step(&mut app, false);
        assert_eq!(here(&app), (WidgetKind::Worktrees, Some(1)));
    }

    #[test]
    fn escape_puts_the_cursor_back() {
        let mut app = app();
        app.ui_mut(WidgetKind::Jobs).table.select(Some(1));
        typed(&mut app, "flaky");
        assert_eq!(here(&app), (WidgetKind::Jobs, Some(2)));
        type_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(here(&app), (WidgetKind::Jobs, Some(1)));
        assert!(app.search.is_none());
    }

    #[test]
    fn no_match_stays_put_and_backspace_recovers() {
        let mut app = app();
        typed(&mut app, "docsx");
        assert_eq!(count(&app), (0, 0));
        type_key(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(here(&app), (WidgetKind::Jobs, Some(1)));
    }

    #[test]
    fn searches_a_diff_by_line() {
        let mut app = app();
        app.view = View::Detail(Detail::Diff(crate::app::DiffView {
            title: "t".into(),
            lines: vec!["fn a()".into(), "fn b()".into(), "let token = 1".into()],
        }));
        typed(&mut app, "token");
        assert_eq!(app.detail_scroll, 2);
    }

    #[test]
    fn highlight_marks_only_the_match() {
        let area = Rect::new(0, 0, 12, 1);
        let mut buf = Buffer::empty(area);
        buf.set_string(0, 0, "an Auth row", Style::new());
        let mark = Style::new().bg(ratatui::style::Color::Yellow);
        highlight(&mut buf, area, "auth", mark);
        let marked: Vec<u16> = (0..12)
            .filter(|x| buf[(*x, 0)].bg == ratatui::style::Color::Yellow)
            .collect();
        assert_eq!(marked, vec![3, 4, 5, 6]);
    }
}

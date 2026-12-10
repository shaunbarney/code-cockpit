//! The settings panel: a modal over the dashboard for choosing which widgets
//! show (and in what order) and how agents and worktrees are listed.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::app::{App, SettingItem};
use crate::settings::{days_label, hours_label};

const WIDTH: u16 = 68;

/// Draw the panel centred in `area` and record its row hit map on the app.
pub fn render(f: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme.clone();
    let cfg = app.cfg.lock().unwrap().clone();
    let Some(ui) = app.settings.as_mut() else {
        return;
    };
    let items = ui.items();
    let inner_w = WIDTH.min(area.width).saturating_sub(2) as usize;

    // Each line carries the item it belongs to (None = heading / spacer).
    let mut lines: Vec<(Line, Option<usize>)> = Vec::new();
    let heading = |text: &str, hint: &str| {
        let pad = inner_w.saturating_sub(text.chars().count() + hint.chars().count() + 2);
        Line::from(vec![
            Span::styled(format!(" {text}"), theme.title()),
            Span::raw(" ".repeat(pad)),
            Span::styled(hint.to_string(), theme.dim_style()),
        ])
    };
    let checkbox = |on: bool, label: &str| {
        let mark = if on { "[x]" } else { "[ ]" };
        let style = if on { Style::new() } else { theme.dim_style() };
        vec![
            Span::styled(format!("{mark} "), Style::new().fg(theme.accent)),
            Span::styled(label.to_string(), style),
        ]
    };
    let choice = |label: &str, value: String| {
        let pad = inner_w.saturating_sub(label.chars().count() + value.chars().count() + 9);
        vec![
            Span::raw(label.to_string()),
            Span::raw(" ".repeat(pad)),
            Span::styled("‹ ", theme.dim_style()),
            Span::styled(value, Style::new().fg(theme.accent)),
            Span::styled(" ›", theme.dim_style()),
        ]
    };

    for (idx, item) in items.iter().enumerate() {
        match item {
            SettingItem::View => {
                lines.push((heading("View", ""), None));
            }
            SettingItem::Widget(0) => {
                lines.push((Line::default(), None));
                let hint = if cfg.is_overview() {
                    "for the separate-widgets view"
                } else {
                    "shown top to bottom"
                };
                lines.push((heading("Widgets", hint), None));
            }
            SettingItem::RepoOnly => {
                lines.push((Line::default(), None));
                lines.push((heading("Agents", "what gets listed"), None));
            }
            SettingItem::StaleDays => {
                lines.push((Line::default(), None));
                lines.push((heading("Worktrees", ""), None));
            }
            _ => {}
        }
        let body = match *item {
            SettingItem::View => choice(
                "Show",
                if cfg.is_overview() {
                    "single overview"
                } else {
                    "separate widgets"
                }
                .to_string(),
            ),
            SettingItem::Widget(i) => {
                let (kind, on) = ui.widgets[i];
                checkbox(on, kind.title())
            }
            SettingItem::RepoOnly => checkbox(cfg.agents.repo_only, "Only agents from this repo"),
            SettingItem::Interactive => checkbox(
                cfg.agents.interactive,
                "Interactive sessions running in this repo",
            ),
            SettingItem::Codex => {
                checkbox(cfg.agents.codex, "Codex sessions (alongside Claude Code)")
            }
            SettingItem::Grok => checkbox(cfg.agents.grok, "Grok Build sessions (formerly Cursor)"),
            SettingItem::OrphanRows => {
                checkbox(cfg.agents.orphan_rows, "Rows for worktrees with no agent")
            }
            SettingItem::HideFinished => choice(
                "Hide finished agents after",
                hours_label(cfg.agents.hide_finished_hours),
            ),
            SettingItem::StaleDays => choice(
                "Mark unattended work stale after",
                days_label(cfg.worktrees.stale_days),
            ),
        };
        let selected = idx == ui.cursor;
        let mut spans = vec![Span::styled(
            if selected { " ▸ " } else { "   " },
            Style::new().fg(theme.accent),
        )];
        spans.extend(body);
        let mut line = Line::from(spans);
        if selected {
            line = line.style(Style::new().add_modifier(Modifier::BOLD));
        }
        lines.push((line, Some(idx)));
    }
    lines.push((Line::default(), None));
    let status = if ui.status.is_empty() {
        "changes apply and save as you make them".to_string()
    } else {
        ui.status.clone()
    };
    let room = inner_w.saturating_sub(1);
    lines.push((
        Line::from(Span::styled(
            format!(" {}", crate::util::ellipsize(&status, room)),
            theme.dim_style(),
        )),
        None,
    ));

    // Size and centre the popup; scroll so the cursor row is always in view.
    let w = WIDTH.min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let popup = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    let view_h = h.saturating_sub(2) as usize;
    let cursor_line = lines
        .iter()
        .position(|(_, it)| *it == Some(ui.cursor))
        .unwrap_or(0);
    let max_scroll = lines.len().saturating_sub(view_h);
    // Keep one line of context above the cursor (so its heading shows) when scrolled.
    let scroll = (cursor_line + 2).saturating_sub(view_h).min(max_scroll);

    ui.hit = lines
        .iter()
        .enumerate()
        .skip(scroll)
        .take(view_h)
        .filter_map(|(n, (_, it))| it.map(|i| (popup.y + 1 + (n - scroll) as u16, i)))
        .collect();
    ui.hit_x = (popup.x + 1, popup.x + w.saturating_sub(1));

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" Settings ")
        .title_style(theme.title())
        .title_bottom(Line::styled(
            " ↑↓ move · space change · ←→ adjust · J/K reorder · Esc close ",
            theme.dim_style(),
        ))
        .border_style(Style::new().fg(theme.accent));
    let text: Vec<Line> = lines.into_iter().map(|(l, _)| l).collect();
    f.render_widget(Clear, popup);
    f.render_widget(
        Paragraph::new(text).block(block).scroll((scroll as u16, 0)),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use ratatui::{backend::TestBackend, Terminal};

    fn draw(app: &mut App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| render(f, f.area(), app)).unwrap();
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

    #[test]
    fn lists_every_widget_and_option_with_current_values() {
        let cfg = crate::config::parse(
            "widgets = [\"jobs\", \"worktrees\"]\n[agents]\norphan_rows = false\nhide_finished_hours = 24\n",
        );
        let mut app = App::with_config(Theme::default(), cfg, None);
        app.open_settings();
        let s = draw(&mut app, 100, 40);
        assert!(s.contains("Settings"));
        // Enabled widgets first, in the configured order, then the hidden ones.
        let jobs = s.find("[x] Jobs").expect("jobs enabled");
        let wts = s.find("[x] Worktrees").expect("worktrees enabled");
        let cost = s.find("[ ] Cost").expect("cost hidden");
        assert!(jobs < wts && wts < cost);
        assert!(s.contains("[ ] Rows for worktrees with no agent"));
        assert!(s.contains("[x] Interactive sessions"));
        assert!(s.contains("24 hours"));
        assert!(s.contains("3 days"));
        // Every item is clickable.
        let ui = app.settings.as_ref().unwrap();
        assert_eq!(ui.hit.len(), ui.items().len());
    }

    #[test]
    fn short_terminal_scrolls_to_keep_the_cursor_visible() {
        let mut app = App::new(Theme::default());
        app.open_settings();
        let last = app.settings.as_ref().unwrap().items().len() - 1;
        app.settings.as_mut().unwrap().cursor = last;
        let s = draw(&mut app, 80, 18);
        assert!(s.contains("▸ Mark unattended work stale after"), "{s}");
        // The first rows scrolled out of view, and aren't clickable.
        assert!(!s.contains("[x] Worktrees"));
        let ui = app.settings.as_ref().unwrap();
        assert!(ui.hit.iter().all(|&(y, _)| y < 18));
        assert!(ui.hit.iter().any(|&(_, i)| i == last));
    }
}

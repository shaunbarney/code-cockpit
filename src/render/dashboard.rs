//! Compose the widget grid for the current size band; dispatch to widget renderers.

use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::app::{App, Detail, View};
use crate::collect::usage::DayUsage;
use crate::layout::{band, cols_for, place, widgets_for, Band, FrameRects};
use crate::render::widgets;
use crate::theme::Theme;
use crate::widget::WidgetKind;

pub fn render(f: &mut Frame, app: &mut App) {
    draw_content(f, app);
    if app.search.is_some() {
        draw_search(f, app);
    }
    if app.show_help {
        draw_help(f, f.area(), &app.theme.clone());
    }
    if app.settings.is_some() {
        crate::render::settings::render(f, f.area(), app);
    }
}

/// Highlight the matches and put the search prompt over the bottom line.
fn draw_search(f: &mut Frame, app: &App) {
    use ratatui::style::Style;
    use ratatui::text::Span;
    let Some(s) = app.search.as_ref() else {
        return;
    };
    let area = f.area();
    if area.height < 2 {
        return;
    }
    let body = Rect {
        height: area.height - 1,
        ..area
    };
    let line = Rect {
        y: area.y + area.height - 1,
        height: 1,
        ..area
    };
    let t = &app.theme;
    crate::search::highlight(f.buffer_mut(), body, &s.query, t.search_match());

    let (at, total) = crate::search::count(app);
    let mut spans = vec![
        Span::styled("  /", Style::new().fg(t.accent)),
        Span::raw(s.query.clone()),
    ];
    if s.typing {
        spans.push(Span::styled("█", Style::new().fg(t.accent)));
    }
    if !s.query.is_empty() {
        spans.push(if total == 0 {
            Span::styled("   no match", Style::new().fg(t.err))
        } else if at == 0 {
            Span::styled(format!("   {total} matches"), t.dim_style())
        } else {
            Span::styled(format!("   {at}/{total}"), t.dim_style())
        });
    }
    let hint = if s.typing {
        "   ⏎ keep · ↑↓ next match · esc cancel"
    } else {
        "   n next · N previous · ⏎ open · esc clear"
    };
    spans.push(Span::styled(hint, t.dim_style()));
    f.render_widget(Clear, line);
    f.render_widget(Paragraph::new(Line::from(spans)), line);
}

fn draw_help(f: &mut Frame, area: Rect, theme: &Theme) {
    const W: u16 = 52;
    const H: u16 = 17;
    let x = area.x + area.width.saturating_sub(W) / 2;
    let y = area.y + area.height.saturating_sub(H) / 2;
    let w = W.min(area.width);
    let h = H.min(area.height);
    let popup = Rect {
        x,
        y,
        width: w,
        height: h,
    };

    let text = concat!(
        "  j k  ↑ ↓       move down / up\n",
        "  h l  ← →       widgets left / right\n",
        "  gg  G          top / bottom\n",
        "  Ctrl-d Ctrl-u  half a page down / up\n",
        "  /              search\n",
        "  n  N           next / previous match\n",
        "  Enter  l       open (l inside a detail view)\n",
        "  Esc  h         back / clear search\n",
        "  Tab            cycle focus\n",
        "  e              expand widget\n",
        "  w              open the worktree (overview)\n",
        "  s              settings: view and widgets\n",
        "  r              refresh now\n",
        "  ?              help\n",
        "  q              quit",
    );

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" Keys ")
        .border_style(ratatui::style::Style::new().fg(theme.accent));

    f.render_widget(Clear, popup);
    f.render_widget(Paragraph::new(text).block(block), popup);
}

fn draw_content(f: &mut Frame, app: &mut App) {
    let area = f.area();

    let now = chrono::Utc::now().timestamp();
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();

    if band(area) == Band::TooSmall {
        let p = Paragraph::new("Resize terminal (need >= 70x18)").alignment(Alignment::Center);
        let v = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .flex(Flex::Center)
        .split(area);
        f.render_widget(p, v[1]);
        app.rects = FrameRects::default();
        return;
    }

    // Detail routing: classify the view without holding a borrow across mutable calls.
    enum DetailRoute {
        Job(usize),
        Worktree,
        Diff,
        Container(usize),
        Cost,
        CostModel(usize),
        Activity,
        Code,
        Ports(usize),
        Repo(usize),
        None,
    }
    let route = match &app.view {
        View::Detail(Detail::Job(i)) => DetailRoute::Job(*i),
        View::Detail(Detail::Worktree) => DetailRoute::Worktree,
        View::Detail(Detail::Diff(_)) => DetailRoute::Diff,
        View::Detail(Detail::Container(i)) => DetailRoute::Container(*i),
        View::Detail(Detail::Cost) => DetailRoute::Cost,
        View::Detail(Detail::CostModel(i)) => DetailRoute::CostModel(*i),
        View::Detail(Detail::Activity) => DetailRoute::Activity,
        View::Detail(Detail::Code) => DetailRoute::Code,
        View::Detail(Detail::Ports(i)) => DetailRoute::Ports(*i),
        View::Detail(Detail::Repo(i)) => DetailRoute::Repo(*i),
        _ => DetailRoute::None,
    };

    match route {
        DetailRoute::Job(idx) => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let job_opt = { app.data.lock().unwrap().jobs.get(idx).cloned() };
            match job_opt {
                Some(job) => {
                    let events = crate::collect::jobs::timeline_for(&job);
                    crate::render::detail::job::render(
                        f,
                        outer[0],
                        &job,
                        &events,
                        &app.theme,
                        now,
                        app.detail_scroll,
                    );
                }
                None => {
                    let p = Paragraph::new("job no longer present — Esc to go back")
                        .style(app.theme.dim_style());
                    f.render_widget(p, outer[0]);
                }
            }
            let line = Line::from("  Esc back · ↑/↓ scroll · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Worktree => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let theme = app.theme.clone();
            let jobs = { app.data.lock().unwrap().jobs.clone() };
            if let Some(detail) = app.wt_detail.clone() {
                crate::render::detail::worktree::render(
                    f,
                    outer[0],
                    &detail,
                    &jobs,
                    &theme,
                    &mut app.detail_table,
                    now,
                );
            } else {
                f.render_widget(
                    Paragraph::new("Loading…").style(app.theme.dim_style()),
                    outer[0],
                );
            }
            f.render_widget(
                Paragraph::new(Line::from("  Esc back · ↑/↓ select · Enter diff · q quit"))
                    .style(theme.dim_style()),
                outer[1],
            );
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Diff => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let theme = app.theme.clone();
            let scroll = app.detail_scroll;
            if let View::Detail(Detail::Diff(dv)) = &app.view {
                crate::render::detail::diff::render(f, outer[0], dv, &theme, scroll);
            }
            f.render_widget(
                Paragraph::new(Line::from("  Esc back · ↑/↓ scroll · q quit"))
                    .style(theme.dim_style()),
                outer[1],
            );
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Container(idx) => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let name = app
                .data
                .lock()
                .unwrap()
                .containers
                .get(idx)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "unknown".to_string());
            crate::render::detail::container::render(
                f,
                outer[0],
                &name,
                &app.container_logs,
                &app.theme,
                app.detail_scroll,
            );
            let line = Line::from("  Esc back · ↑/↓ scroll · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Cost => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let usage = { app.data.lock().unwrap().usage.clone() };
            match usage {
                Some(u) => crate::render::detail::cost::render(
                    f,
                    outer[0],
                    &u,
                    &app.theme,
                    &mut app.detail_table,
                    &today,
                ),
                None => f.render_widget(
                    Paragraph::new("no usage data — Esc to go back").style(app.theme.dim_style()),
                    outer[0],
                ),
            }
            let line = Line::from("  Esc back · ↑/↓ select · Enter model · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::CostModel(idx) => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let usage = { app.data.lock().unwrap().usage.clone() };
            match usage.as_ref().and_then(|u| u.by_model.get(idx)) {
                Some(m) => {
                    let empty: Vec<DayUsage> = Vec::new();
                    let days = usage
                        .as_ref()
                        .and_then(|u| u.by_model_day.get(&m.model))
                        .map(|v| v.as_slice())
                        .unwrap_or(&empty);
                    crate::render::detail::cost::render_model(
                        f,
                        outer[0],
                        m,
                        days,
                        &app.theme,
                        app.detail_scroll,
                    );
                }
                None => f.render_widget(
                    Paragraph::new("model no longer present — Esc to go back")
                        .style(app.theme.dim_style()),
                    outer[0],
                ),
            }
            let line = Line::from("  Esc back · ↑/↓ scroll · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Activity => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let (usage, activity) = {
                let d = app.data.lock().unwrap();
                (d.usage.clone(), d.activity.clone())
            };
            crate::render::detail::activity::render(
                f,
                outer[0],
                usage.as_ref(),
                &activity,
                &app.theme,
                app.detail_scroll,
            );
            let line = Line::from("  Esc back · ↑/↓ scroll · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Code => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let loc = { app.data.lock().unwrap().loc.clone() };
            crate::render::detail::code::render(f, outer[0], &loc, &app.theme);
            let line = Line::from("  Esc back · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Ports(idx) => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let ep = { app.data.lock().unwrap().endpoints.get(idx).cloned() };
            match ep {
                Some(ep) => crate::render::detail::ports::render(f, outer[0], &ep, &app.theme),
                None => f.render_widget(
                    Paragraph::new("endpoint no longer present — Esc to go back")
                        .style(app.theme.dim_style()),
                    outer[0],
                ),
            }
            let line = Line::from("  Esc back · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::Repo(idx) => {
            let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
            let skill = { app.data.lock().unwrap().skills.get(idx).cloned() };
            crate::render::detail::skills::render(
                f,
                outer[0],
                skill.as_ref(),
                &app.theme,
                app.detail_scroll,
            );
            let line = Line::from("  Esc back · ↑/↓ scroll · q quit");
            f.render_widget(Paragraph::new(line).style(app.theme.dim_style()), outer[1]);
            app.rects = FrameRects::default();
            return;
        }
        DetailRoute::None => {}
    }

    let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
    let body = outer[0];
    let b = band(body);

    let (kinds, cols) = match app.view {
        View::Expanded(k) => (vec![k], 1usize),
        _ => {
            let kinds = widgets_for(b, &app.visible);
            let cols = cols_for(b, kinds.len());
            (kinds, cols)
        }
    };
    // Focus must sit on a widget that is actually drawn (the user may have
    // hidden the focused one, or the band may have trimmed it).
    if !kinds.contains(&app.focus) {
        if let Some(&first) = kinds.first() {
            app.focus = first;
        }
    }

    let mut placed = place(body, &kinds, cols);
    // One column of tables: size each to its rows, so a long list isn't cut
    // off by an equal split (title bar + header + borders = 4 rows overhead).
    if cols == 1 && kinds.len() >= 2 {
        let (jobs, wts) = {
            let d = app.data.lock().unwrap();
            (d.jobs.len(), d.worktrees.len())
        };
        let wants: Vec<Option<u16>> = kinds
            .iter()
            .map(|k| match k {
                WidgetKind::Jobs => Some(jobs as u16 + 3),
                WidgetKind::Worktrees => Some(wts as u16 + 3),
                _ => None,
            })
            .collect();
        placed = crate::layout::place_stacked(body, &kinds, &wants);
    }
    app.rects = FrameRects {
        widgets: placed.clone(),
        table_inner: None,
        table_offset: 0,
    };

    let theme = app.theme.clone();
    let focus = app.focus;

    let data = app.data.lock().unwrap();
    let wts = data.worktrees.clone();
    let open_prs = data.open_prs.clone();
    let loc = data.loc.clone();
    let jobs = data.jobs.clone();
    let usage = data.usage.clone();
    let containers = data.containers.clone();
    let endpoints = data.endpoints.clone();
    let tools = data.tools.clone();
    let skills = data.skills.clone();
    let wts_loaded = data.wt_gen > 0;
    drop(data);

    for (kind, rect) in &placed {
        let focused = *kind == focus;
        match kind {
            WidgetKind::Overview => {
                let items = crate::collect::overview::build(&jobs, &wts, &open_prs);
                let st = app.ui.entry(WidgetKind::Overview).or_default();
                app.overview_hits = widgets::overview::render(
                    f,
                    *rect,
                    &items,
                    &theme,
                    focused,
                    &mut st.table,
                    now,
                    wts_loaded,
                );
            }
            WidgetKind::Worktrees => {
                let offset = {
                    let st = app.ui.entry(WidgetKind::Worktrees).or_default();
                    widgets::worktrees::render(
                        f,
                        *rect,
                        &wts,
                        &theme,
                        focused,
                        &mut st.table,
                        now,
                        wts_loaded,
                    );
                    st.table.offset()
                };
                if focused {
                    app.rects.table_inner = Some(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .inner(*rect),
                    );
                    // Fix-7 note: table_offset reflects the PREVIOUS frame's offset (set here,
                    // before render_stateful_widget advances it), so a click in the same frame
                    // as a scroll resolves against last frame's offset and self-corrects next draw.
                    // This is intentional — do not "fix" row_at to compensate.
                    app.rects.table_offset = offset;
                }
            }
            WidgetKind::Code => {
                widgets::code::render(f, *rect, &loc, &theme, focused);
            }
            WidgetKind::Jobs => {
                let offset = {
                    let st = app.ui.entry(WidgetKind::Jobs).or_default();
                    widgets::jobs::render(f, *rect, &jobs, &theme, focused, &mut st.table, now);
                    st.table.offset()
                };
                if focused {
                    app.rects.table_inner = Some(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .inner(*rect),
                    );
                    app.rects.table_offset = offset;
                }
            }
            WidgetKind::Cost => {
                widgets::cost::render(f, *rect, usage.as_ref(), &theme, focused, b, &today);
            }
            WidgetKind::Activity => {
                widgets::activity::render(f, *rect, usage.as_ref(), &theme, focused, b);
            }
            WidgetKind::Docker => {
                let offset = {
                    let st = app.ui.entry(WidgetKind::Docker).or_default();
                    widgets::docker::render(
                        f,
                        *rect,
                        &containers,
                        &theme,
                        focused,
                        b,
                        &mut st.table,
                    );
                    st.table.offset()
                };
                if focused {
                    app.rects.table_inner = Some(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .inner(*rect),
                    );
                    app.rects.table_offset = offset;
                }
            }
            WidgetKind::Ports => {
                let offset = {
                    let st = app.ui.entry(WidgetKind::Ports).or_default();
                    widgets::ports::render(f, *rect, &endpoints, &theme, focused, b, &mut st.table);
                    st.table.offset()
                };
                if focused {
                    app.rects.table_inner = Some(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .inner(*rect),
                    );
                    app.rects.table_offset = offset;
                }
            }
            WidgetKind::Procs => {
                widgets::tools::render(f, *rect, &tools, &theme, focused, b);
            }
            WidgetKind::Repo => {
                let offset = {
                    let st = app.ui.entry(WidgetKind::Repo).or_default();
                    widgets::skills::render(f, *rect, &skills, &theme, focused, b, &mut st.table);
                    st.table.offset()
                };
                if focused {
                    app.rects.table_inner = Some(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .inner(*rect),
                    );
                    app.rects.table_offset = offset;
                }
            }
        }
    }

    footer(f, outer[1], app);
}

fn footer(f: &mut Frame, area: ratatui::layout::Rect, app: &App) {
    use ratatui::style::Style;
    use ratatui::text::Span;
    let n = { app.data.lock().unwrap().worktrees.len() };
    let t = &app.theme;
    let key = |k: &'static str| Span::styled(k, Style::new().fg(t.accent));
    let say = |s: &'static str| Span::styled(s, t.dim_style());
    let mut spans = vec![Span::styled(format!("  {n} worktrees   "), t.dim_style())];
    let overview = app.visible.contains(&WidgetKind::Overview);
    let keys: &[(&'static str, &'static str)] = if overview {
        &[
            ("j k", " move  "),
            ("/", " search  "),
            ("⏎", " agent  "),
            ("w", " worktree  "),
            ("s", " settings  "),
            ("?", " help  "),
            ("q", " quit"),
        ]
    } else {
        &[
            ("j k", " move  "),
            ("/", " search  "),
            ("⏎", " open  "),
            ("tab", " focus  "),
            ("e", " expand  "),
            ("s", " settings  "),
            ("?", " help  "),
            ("q", " quit"),
        ]
    };
    for &(k, what) in keys {
        spans.push(key(k));
        spans.push(say(what));
    }
    // The badge legend, right after the keys.
    spans.push(say("    "));
    for (tool, name) in [
        (crate::collect::jobs::Tool::Claude, " Claude  "),
        (crate::collect::jobs::Tool::Codex, " Codex  "),
        (crate::collect::jobs::Tool::Grok, " Grok"),
    ] {
        let (glyph, color) = t.tool_badge(tool);
        spans.push(Span::styled(glyph, Style::new().fg(color)));
        spans.push(say(name));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use ratatui::{backend::TestBackend, Terminal};

    fn buffer_text(buf: &ratatui::buffer::Buffer) -> String {
        buf.content.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn wide_shows_widget_titles() {
        let mut app = App::new(Theme::default());
        let mut term = Terminal::new(TestBackend::new(200, 60)).unwrap();
        term.draw(|f| render(f, &mut app)).unwrap();
        let s = buffer_text(term.backend().buffer());
        assert!(s.contains("Worktrees"));
        assert!(s.contains("Code"));
    }

    fn draw(app: &mut App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| render(f, app)).unwrap();
        buffer_text(term.backend().buffer())
    }

    #[test]
    fn only_configured_widgets_are_drawn_stacked_full_width() {
        let cfg = crate::config::parse(r#"widgets = ["jobs", "worktrees"]"#);
        let mut app = App::with_config(Theme::default(), cfg, None);
        let s = draw(&mut app, 200, 60);
        assert!(s.contains(" Jobs ") && s.contains(" Worktrees "));
        for hidden in [
            " Cost ", " Code ", " Docker ", " Ports ", " Tools ", " Skills ",
        ] {
            assert!(!s.contains(hidden), "{hidden:?} should be hidden");
        }
        // Jobs on top, Worktrees below, each the full terminal width.
        let rects = &app.rects.widgets;
        assert_eq!(rects.len(), 2);
        assert_eq!((rects[0].0, rects[0].1.width), (WidgetKind::Jobs, 200));
        assert_eq!((rects[1].0, rects[1].1.width), (WidgetKind::Worktrees, 200));
        assert!(rects[1].1.y > rects[0].1.y);
    }

    #[test]
    fn focus_snaps_to_a_drawn_widget() {
        let cfg = crate::config::parse(r#"widgets = ["jobs", "worktrees"]"#);
        let mut app = App::with_config(Theme::default(), cfg, None);
        app.focus = WidgetKind::Docker; // hidden
        draw(&mut app, 120, 40);
        assert_eq!(app.focus, WidgetKind::Jobs);
    }

    #[test]
    fn settings_panel_overlays_the_dashboard() {
        let mut app = App::new(Theme::default());
        app.open_settings();
        let s = draw(&mut app, 160, 50);
        assert!(s.contains(" Settings "));
        assert!(s.contains("[x] Worktrees"));
        assert!(s.contains("Only agents from this repo"));
    }

    #[test]
    fn too_small_shows_guard() {
        let mut app = App::new(Theme::default());
        let mut term = Terminal::new(TestBackend::new(50, 10)).unwrap();
        term.draw(|f| render(f, &mut app)).unwrap();
        let s = buffer_text(term.backend().buffer()).to_lowercase();
        assert!(s.contains("resize"));
    }
}

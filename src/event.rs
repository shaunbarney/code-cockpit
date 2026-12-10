//! Input handling: crossterm key/mouse -> Action -> applied to App, plus the run loop.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

static REFRESH_INFLIGHT: AtomicBool = AtomicBool::new(false);

use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Position, Rect};
use ratatui::widgets::{Block, BorderType, Borders};

use crate::app::{App, Detail, DiffView, View};
use crate::collect::git_detail::{self, DiffMode};
use crate::refresh;
use crate::settings::{self, SettingsAction};
use crate::theme::Theme;
use crate::widget::WidgetKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quit,
    Refresh,
    FocusNext,
    FocusPrev,
    FocusUp,
    FocusDown,
    FocusLeft,
    FocusRight,
    Up,
    Down,
    Expand,
    Drill,
    Back,
    Help,
    Settings,
    /// Open the selected overview row's worktree.
    Worktree,
    Search,
    NextMatch,
    PrevMatch,
    Top,
    Bottom,
    HalfPageDown,
    HalfPageUp,
    None,
}

/// Pure key -> action map.
pub fn map_key(code: KeyCode, mods: KeyModifiers) -> Action {
    if code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL) {
        return Action::Quit;
    }
    if mods.contains(KeyModifiers::CONTROL) {
        return match code {
            KeyCode::Char('d') | KeyCode::Char('f') => Action::HalfPageDown,
            KeyCode::Char('u') | KeyCode::Char('b') => Action::HalfPageUp,
            _ => Action::None,
        };
    }
    match code {
        KeyCode::Char('/') => Action::Search,
        KeyCode::Char('w') => Action::Worktree,
        KeyCode::Char('n') => Action::NextMatch,
        KeyCode::Char('N') => Action::PrevMatch,
        KeyCode::Char('G') | KeyCode::End => Action::Bottom,
        KeyCode::Home => Action::Top,
        KeyCode::PageDown => Action::HalfPageDown,
        KeyCode::PageUp => Action::HalfPageUp,
        KeyCode::Char('q') => Action::Quit,
        KeyCode::Esc => Action::Back,
        KeyCode::Char('r') => Action::Refresh,
        KeyCode::Tab => Action::FocusNext,
        KeyCode::BackTab => Action::FocusPrev,
        KeyCode::Right | KeyCode::Char('l') => Action::FocusRight,
        KeyCode::Left | KeyCode::Char('h') => Action::FocusLeft,
        KeyCode::Up | KeyCode::Char('k') => Action::FocusUp,
        KeyCode::Down | KeyCode::Char('j') => Action::FocusDown,
        KeyCode::Char('e') => Action::Expand,
        KeyCode::Enter => Action::Drill,
        KeyCode::Char('?') => Action::Help,
        KeyCode::Char('s') | KeyCode::Char(',') => Action::Settings,
        _ => Action::None,
    }
}

/// Pure: which table row does a click at terminal row `y` hit, given the table's
/// inner rect (header at inner.y, data rows from inner.y+1) and current scroll offset.
pub fn row_at(inner: Rect, offset: usize, y: u16) -> Option<usize> {
    if y <= inner.y {
        return None;
    }
    Some(offset + (y - inner.y - 1) as usize)
}

fn row_count(app: &App, kind: WidgetKind) -> usize {
    match kind {
        WidgetKind::Overview => app.overview().len(),
        WidgetKind::Worktrees => app.data.lock().unwrap().worktrees.len(),
        WidgetKind::Jobs => app.data.lock().unwrap().jobs.len(),
        WidgetKind::Docker => app.data.lock().unwrap().containers.len(),
        WidgetKind::Ports => app.data.lock().unwrap().endpoints.len(),
        WidgetKind::Repo => app.data.lock().unwrap().skills.len(),
        _ => 0, // extended per phase as more widgets become selectable
    }
}

fn is_table_widget(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Overview
            | WidgetKind::Worktrees
            | WidgetKind::Jobs
            | WidgetKind::Docker
            | WidgetKind::Ports
            | WidgetKind::Repo
    )
}

fn move_selection(app: &mut App, down: bool) {
    let n = row_count(app, app.focus);
    if n == 0 {
        return;
    }
    let st = app.focus_ui_mut();
    let cur = st.table.selected().unwrap_or(0);
    let next = if down {
        (cur + 1).min(n - 1)
    } else {
        cur.saturating_sub(1)
    };
    st.table.select(Some(next));
}

/// Combined file list in render order: uncommitted (staged then unstaged) THEN committed.
fn combined_files(d: &git_detail::WorktreeDetail) -> Vec<(String, DiffMode)> {
    let mut v: Vec<(String, DiffMode)> = Vec::new();
    for f in &d.uncommitted_files {
        v.push((
            f.path.clone(),
            if f.staged {
                DiffMode::Staged
            } else {
                DiffMode::Unstaged
            },
        ));
    }
    for f in &d.committed_files {
        v.push((f.path.clone(), DiffMode::Committed));
    }
    v
}

fn wt_file_count(app: &App) -> usize {
    app.wt_detail
        .as_ref()
        .map(|d| d.uncommitted_files.len() + d.committed_files.len())
        .unwrap_or(0)
}

fn open_worktree_detail(app: &mut App) {
    let Some(idx) = app
        .ui
        .get(&WidgetKind::Worktrees)
        .and_then(|u| u.table.selected())
    else {
        return;
    };
    show_worktree(app, idx);
}

/// Open the detail view for worktree `idx`.
fn show_worktree(app: &mut App, idx: usize) {
    let wt = app.data.lock().unwrap().worktrees.get(idx).cloned();
    let Some(wt) = wt else { return };
    let detail = git_detail::worktree_detail(&wt.path, &wt.name, &wt.branch);
    app.wt_detail = Some(detail);
    app.last_wt_idx = Some(idx);
    app.detail_table = ratatui::widgets::TableState::default();
    app.detail_table.select(Some(0));
    app.view = View::Detail(Detail::Worktree);
}

/// The overview row under the cursor.
fn overview_selection(app: &App) -> Option<crate::collect::overview::Item> {
    let i = app.ui.get(&WidgetKind::Overview)?.table.selected()?;
    app.overview().into_iter().nth(i)
}

/// Enter on the overview: the agent if the row has one, else its worktree.
fn open_overview_row(app: &mut App) {
    let Some(item) = overview_selection(app) else {
        return;
    };
    if let Some(job) = item.job {
        app.view = View::Detail(Detail::Job(job));
        app.detail_scroll = 0;
    } else if let Some(wt) = item.wt {
        show_worktree(app, wt);
    }
}

fn open_container_detail(app: &mut App) {
    let Some(idx) = app
        .ui
        .get(&WidgetKind::Docker)
        .and_then(|u| u.table.selected())
    else {
        return;
    };
    let c = app.data.lock().unwrap().containers.get(idx).cloned();
    let Some(c) = c else { return };
    app.container_logs = crate::collect::docker::container_logs(&c.id, 300);
    app.view = View::Detail(Detail::Container(idx));
    app.detail_scroll = 0;
}

fn open_cost_detail(app: &mut App) {
    if app.data.lock().unwrap().usage.is_none() {
        return;
    }
    app.detail_table = ratatui::widgets::TableState::default();
    app.detail_table.select(Some(0));
    app.detail_scroll = 0;
    app.view = View::Detail(Detail::Cost);
}

fn open_cost_model(app: &mut App) {
    let Some(sel) = app.detail_table.selected() else {
        return;
    };
    let n = app
        .data
        .lock()
        .unwrap()
        .usage
        .as_ref()
        .map(|u| u.by_model.len())
        .unwrap_or(0);
    if sel < n {
        app.view = View::Detail(Detail::CostModel(sel));
        app.detail_scroll = 0;
    }
}

fn open_file_diff(app: &mut App) {
    let Some(detail) = app.wt_detail.clone() else {
        return;
    };
    let Some(sel) = app.detail_table.selected() else {
        return;
    };
    let files = combined_files(&detail);
    let Some((path, mode)) = files.get(sel) else {
        return;
    };
    let lines = git_detail::file_diff(&detail.path, path, *mode);
    let label = match mode {
        DiffMode::Staged => "staged",
        DiffMode::Unstaged => "unstaged",
        DiffMode::Committed => "committed",
    };
    app.view = View::Detail(Detail::Diff(DiffView {
        title: format!("{} · {}", path, label),
        lines,
    }));
    app.detail_scroll = 0;
}

#[derive(Clone, Copy)]
enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// Move focus to the nearest widget in `dir`, using the current frame's widget rects
/// (`app.rects.widgets`). No-op if there is no widget in that direction.
fn focus_dir(app: &mut App, dir: Dir) {
    let cur = app.focus;
    let target = {
        let rects = &app.rects.widgets;
        let Some(cur_rect) = rects.iter().find(|(k, _)| *k == cur).map(|(_, r)| *r) else {
            return;
        };
        let cx = cur_rect.x as i32 + cur_rect.width as i32 / 2;
        let cy = cur_rect.y as i32 + cur_rect.height as i32 / 2;
        let mut best: Option<WidgetKind> = None;
        let mut best_score = i32::MAX;
        for (k, r) in rects {
            if *k == cur {
                continue;
            }
            let rx = r.x as i32 + r.width as i32 / 2;
            let ry = r.y as i32 + r.height as i32 / 2;
            // primary = distance along the travel axis, secondary = off-axis offset.
            let (primary, secondary, valid) = match dir {
                Dir::Down => (ry - cy, (rx - cx).abs(), ry > cy),
                Dir::Up => (cy - ry, (rx - cx).abs(), ry < cy),
                Dir::Right => (rx - cx, (ry - cy).abs(), rx > cx),
                Dir::Left => (cx - rx, (ry - cy).abs(), rx < cx),
            };
            if !valid {
                continue;
            }
            let score = primary * 4 + secondary;
            if score < best_score {
                best_score = score;
                best = Some(*k);
            }
        }
        best
    };
    if let Some(k) = target {
        app.focus = k;
    }
}

/// Up/Down on the dashboard: move the row selection inside the focused table,
/// and only at its first/last row hand focus to the widget above/below
/// (selecting the row nearest the one you came from). Widgets that aren't
/// tables, or are empty, just pass focus on.
fn arrow_in_dashboard(app: &mut App, down: bool) {
    let n = row_count(app, app.focus);
    let cur = app.ui.get(&app.focus).and_then(|u| u.table.selected());
    let can_move = is_table_widget(app.focus)
        && n > 0
        && match (down, cur) {
            (true, None) => true,
            (true, Some(i)) => i + 1 < n,
            (false, None) => false,
            (false, Some(i)) => i > 0,
        };
    if can_move {
        if cur.is_none() {
            app.focus_ui_mut().table.select(Some(0));
        } else {
            move_selection(app, down);
        }
        return;
    }
    let before = app.focus;
    focus_dir(app, if down { Dir::Down } else { Dir::Up });
    if app.focus != before && is_table_widget(app.focus) {
        let m = row_count(app, app.focus);
        if m > 0 {
            let row = if down { 0 } else { m - 1 };
            app.focus_ui_mut().table.select(Some(row));
        }
    }
}

/// Rows moved by `Ctrl-d` / `Ctrl-u`.
const HALF_PAGE: isize = 10;

/// Move the cursor of whatever is on screen by `delta` rows, clamped to its
/// ends (`isize::MIN` / `MAX` = top / bottom).
fn jump(app: &mut App, delta: isize) {
    let to = |cur: usize, len: usize| {
        (cur as isize)
            .saturating_add(delta)
            .clamp(0, len.saturating_sub(1) as isize) as usize
    };
    match &app.view {
        View::Detail(Detail::Worktree) => {
            let row = to(app.detail_table.selected().unwrap_or(0), wt_file_count(app));
            app.detail_table.select(Some(row));
        }
        View::Detail(Detail::Cost) => {
            let n = app
                .data
                .lock()
                .unwrap()
                .usage
                .as_ref()
                .map_or(0, |u| u.by_model.len());
            let row = to(app.detail_table.selected().unwrap_or(0), n);
            app.detail_table.select(Some(row));
        }
        View::Detail(_) => {
            // Views without a known line count just scroll by the delta.
            let n = match crate::search::detail_lines(app).len() {
                0 if delta == isize::MAX => return,
                0 => u16::MAX as usize,
                n => n,
            };
            app.detail_scroll = to(app.detail_scroll as usize, n).min(u16::MAX as usize) as u16;
        }
        _ => {
            let n = row_count(app, app.focus);
            if n > 0 {
                let st = app.focus_ui_mut();
                let row = to(st.table.selected().unwrap_or(0), n);
                st.table.select(Some(row));
            }
        }
    }
}

/// One key press: the settings panel or search prompt takes it if open,
/// otherwise it's a normal-mode command.
fn handle_key(app: &mut App, code: KeyCode, mods: KeyModifiers, root: &str) {
    if app.settings.is_some() {
        // Modal: the panel owns the keyboard while it's open.
        apply_settings(app, settings::map_key(code, mods), root);
    } else if app.search.as_ref().is_some_and(|s| s.typing) {
        crate::search::type_key(app, code, mods);
    } else if code == KeyCode::Char('g') && !mods.contains(KeyModifiers::CONTROL) {
        // `gg` — the first `g` waits for the second.
        if std::mem::replace(&mut app.pending_g, true) {
            app.pending_g = false;
            apply(app, Action::Top, root);
        }
    } else {
        app.pending_g = false;
        apply(app, map_key(code, mods), root);
    }
}

/// In-widget "up": detail row-select / scroll, or dashboard table row-select.
/// Driven by `k`/Up off the dashboard grid, and by the scroll wheel.
fn select_up(app: &mut App) {
    match &app.view {
        View::Detail(Detail::Worktree) | View::Detail(Detail::Cost) => {
            let s = app.detail_table.selected().unwrap_or(0);
            app.detail_table.select(Some(s.saturating_sub(1)));
        }
        View::Detail(_) => {
            app.detail_scroll = app.detail_scroll.saturating_sub(1);
        }
        _ => move_selection(app, false),
    }
}

/// In-widget "down": counterpart to [`select_up`].
fn select_down(app: &mut App) {
    match &app.view {
        View::Detail(Detail::Worktree) => {
            let n = wt_file_count(app);
            if n > 0 {
                let s = app.detail_table.selected().unwrap_or(0);
                app.detail_table.select(Some((s + 1).min(n - 1)));
            }
        }
        View::Detail(Detail::Cost) => {
            let n = app
                .data
                .lock()
                .unwrap()
                .usage
                .as_ref()
                .map(|u| u.by_model.len())
                .unwrap_or(0);
            if n > 0 {
                let s = app.detail_table.selected().unwrap_or(0);
                app.detail_table.select(Some((s + 1).min(n - 1)));
            }
        }
        View::Detail(_) => {
            app.detail_scroll = app.detail_scroll.saturating_add(1);
        }
        _ => move_selection(app, true),
    }
}

fn apply(app: &mut App, action: Action, root: &str) {
    match action {
        Action::Quit => app.should_quit = true,
        // The demo's data is built in; refreshing would replace it with yours.
        Action::Refresh if app.demo => {}
        Action::Refresh => {
            if REFRESH_INFLIGHT
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let d = app.data.clone();
                let c = app.cfg.clone();
                let r = root.to_string();
                thread::spawn(move || {
                    refresh::refresh_now(&r, &d, &c);
                    REFRESH_INFLIGHT.store(false, Ordering::Release);
                });
            }
        }
        Action::Settings => {
            app.show_help = false;
            app.open_settings();
        }
        Action::FocusNext => app.focus_next(),
        Action::FocusPrev => app.focus_prev(),
        Action::FocusUp => {
            if matches!(app.view, View::Dashboard) {
                arrow_in_dashboard(app, false);
            } else {
                select_up(app);
            }
        }
        Action::FocusDown => {
            if matches!(app.view, View::Dashboard) {
                arrow_in_dashboard(app, true);
            } else {
                select_down(app);
            }
        }
        // h/l move across widgets; inside a view they're back/open.
        Action::FocusLeft => {
            if matches!(app.view, View::Dashboard) {
                focus_dir(app, Dir::Left);
            } else {
                app.back();
            }
        }
        Action::FocusRight => {
            if matches!(app.view, View::Dashboard) {
                focus_dir(app, Dir::Right);
            } else {
                apply(app, Action::Drill, root);
            }
        }
        Action::Search => {
            app.show_help = false;
            crate::search::open(app);
        }
        Action::Worktree => {
            let on_list = matches!(app.view, View::Dashboard | View::Expanded(_));
            if on_list && app.focus == WidgetKind::Overview {
                if let Some(wt) = overview_selection(app).and_then(|i| i.wt) {
                    show_worktree(app, wt);
                }
            }
        }
        Action::NextMatch => crate::search::step(app, true),
        Action::PrevMatch => crate::search::step(app, false),
        Action::Top => jump(app, isize::MIN),
        Action::Bottom => jump(app, isize::MAX),
        Action::HalfPageDown => jump(app, HALF_PAGE),
        Action::HalfPageUp => jump(app, -HALF_PAGE),
        Action::Up => select_up(app),
        Action::Down => select_down(app),
        Action::Expand => app.expand_focused(),
        Action::Help => app.show_help = !app.show_help,
        Action::Back => {
            if app.show_help {
                app.show_help = false;
            } else if app.search.take().is_some() {
                // First Esc drops the search highlight (vim's `:noh`).
            } else {
                app.back();
            }
        }
        Action::Drill => match &app.view {
            View::Dashboard | View::Expanded(_) => match app.focus {
                WidgetKind::Overview => open_overview_row(app),
                WidgetKind::Worktrees => open_worktree_detail(app),
                WidgetKind::Jobs => {
                    if let Some(idx) = app
                        .ui
                        .get(&WidgetKind::Jobs)
                        .and_then(|u| u.table.selected())
                    {
                        let n = app.data.lock().unwrap().jobs.len();
                        if idx < n {
                            app.view = View::Detail(Detail::Job(idx));
                            app.detail_scroll = 0;
                        }
                    }
                }
                WidgetKind::Docker => open_container_detail(app),
                WidgetKind::Cost => open_cost_detail(app),
                WidgetKind::Activity => {
                    if app.data.lock().unwrap().usage.is_some()
                        || !app.data.lock().unwrap().activity.is_empty()
                    {
                        app.view = View::Detail(Detail::Activity);
                        app.detail_scroll = 0;
                    }
                }
                WidgetKind::Code => {
                    if !app.data.lock().unwrap().loc.is_empty() {
                        app.view = View::Detail(Detail::Code);
                        app.detail_scroll = 0;
                    }
                }
                WidgetKind::Ports => {
                    if let Some(idx) = app
                        .ui
                        .get(&WidgetKind::Ports)
                        .and_then(|u| u.table.selected())
                    {
                        let n = app.data.lock().unwrap().endpoints.len();
                        if idx < n {
                            app.view = View::Detail(Detail::Ports(idx));
                            app.detail_scroll = 0;
                        }
                    }
                }
                WidgetKind::Repo => {
                    // The Repo slot hosts the Skills table — drill into a skill.
                    if let Some(idx) = app
                        .ui
                        .get(&WidgetKind::Repo)
                        .and_then(|u| u.table.selected())
                    {
                        if idx < app.data.lock().unwrap().skills.len() {
                            app.view = View::Detail(Detail::Repo(idx));
                            app.detail_scroll = 0;
                        }
                    }
                }
                WidgetKind::Procs => {} // Tools widget — not drillable
            },
            View::Detail(Detail::Worktree) => open_file_diff(app),
            View::Detail(Detail::Cost) => open_cost_model(app),
            _ => {}
        },
        Action::None => {}
    }
}

/// Run a settings-panel action, then make its effect visible immediately:
/// re-join agents/worktrees under the new rules, and fetch data for a widget
/// that was just switched on rather than waiting for its next tick.
fn apply_settings(app: &mut App, action: SettingsAction, root: &str) {
    let out = settings::apply(app, action);
    if out.changed && !app.demo {
        refresh::relink(root, &app.data, &app.cfg);
    }
    if out.widget_enabled {
        apply(app, Action::Refresh, root);
    }
}

fn handle_mouse(app: &mut App, m: MouseEvent, root: &str) {
    let pos = Position {
        x: m.column,
        y: m.row,
    };
    // The settings panel is modal: clicks land on its rows, nothing behind it.
    if let Some(ui) = app.settings.as_mut() {
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(i) = ui.item_at(pos.x, pos.y) {
                    ui.cursor = i;
                    apply_settings(app, SettingsAction::Toggle, root);
                }
            }
            MouseEventKind::ScrollDown => apply_settings(app, SettingsAction::Down, root),
            MouseEventKind::ScrollUp => apply_settings(app, SettingsAction::Up, root),
            _ => {}
        }
        return;
    }
    match m.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some(kind) = app.rects.widget_at(pos) {
                app.focus = kind;
                if kind == WidgetKind::Overview {
                    // Its group headings mean screen rows don't map 1:1.
                    if let Some(&(_, row)) = app.overview_hits.iter().find(|h| h.0 == pos.y) {
                        app.ui_mut(kind).table.select(Some(row));
                    }
                    return;
                }
                if is_table_widget(kind) {
                    if let Some((_, outer)) =
                        app.rects.widgets.iter().find(|(k, _)| *k == kind).copied()
                    {
                        let inner = Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .inner(outer);
                        if inner.contains(pos) {
                            let offset = app.ui_offset(kind);
                            if let Some(row) = row_at(inner, offset, pos.y) {
                                if row < row_count(app, kind) {
                                    app.ui_mut(kind).table.select(Some(row));
                                }
                            }
                        }
                    }
                }
            }
        }
        MouseEventKind::ScrollDown => apply(app, Action::Down, root),
        MouseEventKind::ScrollUp => apply(app, Action::Up, root),
        _ => {}
    }
}

/// Enter alt-screen + mouse capture, run the loop, restore on exit (incl. panic via ratatui hook).
pub fn run(root: &str) -> io::Result<()> {
    let (cfg, cfg_path) = crate::config::load_with_path();
    let app = App::with_config(Theme::default(), cfg, cfg_path);
    run_app(app, Some(root))
}

/// The cockpit on built-in demo data (`--demo`): no refresh threads, nothing
/// read from this machine.
pub fn run_demo() -> io::Result<()> {
    run_app(crate::demo::app(chrono::Utc::now().timestamp()), None)
}

/// Run the UI. With a `root`, background refresh threads keep the data live.
fn run_app(mut app: App, root: Option<&str>) -> io::Result<()> {
    let mut term = ratatui::init();
    if let Err(e) = execute!(io::stdout(), EnableMouseCapture) {
        ratatui::restore();
        return Err(e);
    }
    let stop = root.map(|r| refresh::spawn(r.to_string(), app.data.clone(), app.cfg.clone()));
    let res = event_loop(&mut term, &mut app, root.unwrap_or("."));
    if let Some(stop) = stop {
        stop.store(true, Ordering::Relaxed);
    }
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    res
}

fn event_loop<B: ratatui::backend::Backend>(
    term: &mut ratatui::Terminal<B>,
    app: &mut App,
    root: &str,
) -> io::Result<()> {
    // Redraw only when the data revision changes or input arrives, so an idle
    // dashboard does no work. `u64::MAX` forces the first frame. Background
    // refreshes bump `rev` every 2–10 s, which keeps time-based fields (ages,
    // reset countdowns) ticking without a busy redraw loop.
    let mut last_rev = u64::MAX;
    loop {
        let rev = { app.data.lock().unwrap().rev };
        if rev != last_rev {
            term.draw(|f| crate::render::dashboard::render(f, app))?;
            last_rev = rev;
        }
        if app.should_quit {
            break;
        }
        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    handle_key(app, k.code, k.modifiers, root);
                }
                Event::Mouse(m) => handle_mouse(app, m, root),
                Event::Resize(_, _) => last_rev = u64::MAX, // force a redraw next iteration
                _ => {}
            }
            // Input may have changed view/scroll state — redraw regardless of rev.
            if !app.should_quit {
                term.draw(|f| crate::render::dashboard::render(f, app))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_keys() {
        assert!(matches!(
            map_key(KeyCode::Char('q'), KeyModifiers::NONE),
            Action::Quit
        ));
        assert!(matches!(
            map_key(KeyCode::Char('e'), KeyModifiers::NONE),
            Action::Expand
        ));
        assert!(matches!(
            map_key(KeyCode::Tab, KeyModifiers::NONE),
            Action::FocusNext
        ));
        assert!(matches!(
            map_key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Action::Quit
        ));
        assert!(matches!(
            map_key(KeyCode::Enter, KeyModifiers::NONE),
            Action::Drill
        ));
        // j/k are the arrows, vim-style.
        assert!(matches!(
            map_key(KeyCode::Down, KeyModifiers::NONE),
            Action::FocusDown
        ));
        assert!(matches!(
            map_key(KeyCode::Left, KeyModifiers::NONE),
            Action::FocusLeft
        ));
        assert!(matches!(
            map_key(KeyCode::Char('j'), KeyModifiers::NONE),
            Action::FocusDown
        ));
        assert!(matches!(
            map_key(KeyCode::Char('k'), KeyModifiers::NONE),
            Action::FocusUp
        ));
    }

    #[test]
    fn arrows_move_focus_spatially() {
        let mut app = App::new(Theme::default());
        // Two widgets stacked vertically: Worktrees on top, Jobs below.
        app.rects.widgets = vec![
            (
                WidgetKind::Worktrees,
                Rect {
                    x: 0,
                    y: 0,
                    width: 40,
                    height: 10,
                },
            ),
            (
                WidgetKind::Jobs,
                Rect {
                    x: 0,
                    y: 10,
                    width: 40,
                    height: 10,
                },
            ),
        ];
        app.focus = WidgetKind::Worktrees;
        apply(&mut app, Action::FocusDown, ".");
        assert_eq!(app.focus, WidgetKind::Jobs);
        apply(&mut app, Action::FocusUp, ".");
        assert_eq!(app.focus, WidgetKind::Worktrees);
        // Nothing to the left → focus stays put.
        apply(&mut app, Action::FocusLeft, ".");
        assert_eq!(app.focus, WidgetKind::Worktrees);
    }
    #[test]
    fn arrows_walk_rows_then_cross_to_next_widget() {
        use crate::collect::git::Worktree;
        let mut app = App::new(Theme::default());
        app.data.lock().unwrap().worktrees = vec![Worktree::default(), Worktree::default()];
        app.rects.widgets = vec![
            (
                WidgetKind::Worktrees,
                Rect {
                    x: 0,
                    y: 0,
                    width: 40,
                    height: 10,
                },
            ),
            (
                WidgetKind::Jobs,
                Rect {
                    x: 0,
                    y: 10,
                    width: 40,
                    height: 10,
                },
            ),
        ];
        app.focus = WidgetKind::Worktrees;
        let sel = |a: &App| {
            a.ui.get(&WidgetKind::Worktrees)
                .and_then(|u| u.table.selected())
        };
        apply(&mut app, Action::FocusDown, ".");
        assert_eq!((app.focus, sel(&app)), (WidgetKind::Worktrees, Some(0)));
        apply(&mut app, Action::FocusDown, ".");
        assert_eq!((app.focus, sel(&app)), (WidgetKind::Worktrees, Some(1)));
        apply(&mut app, Action::FocusUp, ".");
        assert_eq!((app.focus, sel(&app)), (WidgetKind::Worktrees, Some(0)));
        // First row + up: nothing above, focus stays; last row + down: Jobs is empty
        // so focus still moves to it.
        apply(&mut app, Action::FocusDown, ".");
        apply(&mut app, Action::FocusDown, ".");
        assert_eq!(app.focus, WidgetKind::Jobs);
    }

    #[test]
    fn vim_motions_and_search_through_the_key_handler() {
        use crate::collect::git::Worktree;
        let mut app = App::new(Theme::default());
        app.data.lock().unwrap().worktrees = (0..30)
            .map(|i| Worktree {
                name: format!("wt-{i}"),
                ..Worktree::default()
            })
            .collect();
        app.focus = WidgetKind::Worktrees;
        let press = |app: &mut App, c: char, mods| handle_key(app, KeyCode::Char(c), mods, ".");
        let row = |app: &App| {
            app.ui
                .get(&WidgetKind::Worktrees)
                .and_then(|u| u.table.selected())
        };
        let none = KeyModifiers::NONE;
        press(&mut app, 'G', KeyModifiers::SHIFT);
        assert_eq!(row(&app), Some(29));
        press(&mut app, 'g', none);
        assert_eq!(row(&app), Some(29), "one g only arms");
        press(&mut app, 'g', none);
        assert_eq!(row(&app), Some(0));
        press(&mut app, 'd', KeyModifiers::CONTROL);
        assert_eq!(row(&app), Some(10));
        press(&mut app, 'u', KeyModifiers::CONTROL);
        assert_eq!(row(&app), Some(0));
        press(&mut app, 'j', none);
        assert_eq!(row(&app), Some(1));

        // While the prompt is open, command letters are just text.
        press(&mut app, '/', none);
        for c in "wt-2".chars() {
            press(&mut app, c, none);
        }
        press(&mut app, 'q', none);
        assert!(!app.should_quit);
        handle_key(&mut app, KeyCode::Backspace, none, ".");
        handle_key(&mut app, KeyCode::Enter, none, ".");
        assert_eq!(row(&app), Some(2));
        press(&mut app, 'n', none);
        assert_eq!(row(&app), Some(20));
        press(&mut app, 'N', KeyModifiers::SHIFT);
        assert_eq!(row(&app), Some(2));
        handle_key(&mut app, KeyCode::Esc, none, ".");
        assert!(app.search.is_none());
    }

    #[test]
    fn switching_view_in_the_demo_keeps_the_demo_data() {
        let mut app = crate::demo::app(1_800_000_000);
        let jobs = app.data.lock().unwrap().jobs.len();
        let none = KeyModifiers::NONE;
        for key in [KeyCode::Char('s'), KeyCode::Char(' '), KeyCode::Esc] {
            handle_key(&mut app, key, none, ".");
        }
        assert_eq!(app.visible, vec![WidgetKind::Jobs, WidgetKind::Worktrees]);
        assert_eq!(app.data.lock().unwrap().jobs.len(), jobs);
    }

    #[test]
    fn s_opens_settings_and_closes_help() {
        assert!(matches!(
            map_key(KeyCode::Char('s'), KeyModifiers::NONE),
            Action::Settings
        ));
        let mut app = App::new(Theme::default());
        app.show_help = true;
        apply(&mut app, Action::Settings, ".");
        assert!(app.settings.is_some());
        assert!(!app.show_help);
    }

    #[test]
    fn settings_hit_test_only_matches_drawn_item_rows() {
        let mut app = App::new(Theme::default());
        app.open_settings();
        let ui = app.settings.as_mut().unwrap();
        // As if the panel was drawn with item 2 on screen row 7, columns 10..60.
        ui.hit = vec![(7, 2)];
        ui.hit_x = (10, 60);
        assert_eq!(ui.item_at(20, 7), Some(2));
        assert_eq!(ui.item_at(2, 7), None); // left of the panel
        assert_eq!(ui.item_at(60, 7), None); // on its right border
        assert_eq!(ui.item_at(20, 9), None); // a heading / blank row
    }

    #[test]
    fn row_at_maps_clicks() {
        let inner = Rect {
            x: 0,
            y: 5,
            width: 20,
            height: 10,
        };
        assert_eq!(row_at(inner, 0, 5), None); // header row
        assert_eq!(row_at(inner, 0, 6), Some(0)); // first data row
        assert_eq!(row_at(inner, 3, 7), Some(4)); // offset 3 + 2nd visible row
    }

    #[test]
    fn cost_drill_and_back() {
        let mut app = App::new(Theme::default());
        // Seed minimal usage so the drill is allowed.
        {
            let mut d = app.data.lock().unwrap();
            d.usage = Some(crate::collect::usage::UsageTotals {
                by_model: vec![crate::collect::usage::ModelUsage {
                    model: "claude-x".into(),
                    cost_usd: 1.0,
                    input: 1,
                    output: 1,
                    cache_write: 0,
                    cache_read: 0,
                }],
                ..Default::default()
            });
        }
        app.focus = WidgetKind::Cost;
        apply(&mut app, Action::Drill, ".");
        assert!(matches!(app.view, View::Detail(Detail::Cost)));
        // Enter on the selected model drills one level deeper.
        apply(&mut app, Action::Drill, ".");
        assert!(matches!(app.view, View::Detail(Detail::CostModel(0))));
        // Back pops CostModel -> Cost, then Cost -> Dashboard.
        apply(&mut app, Action::Back, ".");
        assert!(matches!(app.view, View::Detail(Detail::Cost)));
        apply(&mut app, Action::Back, ".");
        assert!(matches!(app.view, View::Dashboard));
    }

    #[test]
    fn skills_drill_opens_detail() {
        let mut app = App::new(Theme::default());
        {
            let mut d = app.data.lock().unwrap();
            d.skills.push(crate::collect::skills::Skill {
                name: "deploy".into(),
                description: "Ship it.".into(),
                source: "personal".into(),
                path: None,
                uses: 3,
                last_used: None,
            });
        }
        app.focus = WidgetKind::Repo; // the Repo slot hosts the Skills table
                                      // Select the first row, then drill.
        app.ui
            .entry(WidgetKind::Repo)
            .or_default()
            .table
            .select(Some(0));
        apply(&mut app, Action::Drill, ".");
        assert!(matches!(app.view, View::Detail(Detail::Repo(0))));
        apply(&mut app, Action::Back, ".");
        assert!(matches!(app.view, View::Dashboard));
    }
}

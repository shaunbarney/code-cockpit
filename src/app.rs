//! Application state and view stack.

use ratatui::widgets::TableState;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::collect::git::Worktree;
use crate::collect::loc::LocRow;
use crate::layout::FrameRects;
use crate::theme::Theme;
use crate::widget::WidgetKind;

/// All cached datasets shown on the dashboard. Extended per phase.
#[derive(Default)]
pub struct DashboardData {
    pub worktrees: Vec<Worktree>,
    /// Every open PR in the repo, including ones with no worktree.
    pub open_prs: Vec<crate::collect::prs::OpenPr>,
    pub loc: Vec<LocRow>,
    pub jobs: Vec<crate::collect::jobs::Job>,
    pub usage: Option<crate::collect::usage::UsageTotals>,
    pub activity: Vec<(String, u32)>,
    pub containers: Vec<crate::collect::docker::Container>,
    pub endpoints: Vec<crate::collect::ports::Endpoint>,
    pub tools: Vec<crate::collect::tools::ToolStat>,
    pub skills: Vec<crate::collect::skills::Skill>,
    /// Live sessions from `claude agents --json` (input to the agent/worktree
    /// join, not rendered directly).
    pub live: Vec<crate::collect::agents::LiveSession>,
    /// Bumped whenever freshly gathered git data replaces `worktrees`.
    pub wt_gen: u64,
    /// Monotonic revision, bumped by every `publish_*`. The render loop redraws
    /// only when this changes (or on input), so an idle dashboard costs no CPU.
    pub rev: u64,
}

/// A scrollable in-app diff/log view. Scroll position lives in `App::detail_scroll`.
#[derive(Clone, Default)]
pub struct DiffView {
    pub title: String,
    pub lines: Vec<String>,
}

/// A drill-in detail target. The worktree detail keys off `App::last_wt_idx`/`wt_detail`,
/// so it carries no index; job/container detail render directly by index.
pub enum Detail {
    Worktree,
    Job(usize),
    Container(usize),
    Diff(DiffView),
    Cost,
    CostModel(usize),
    Activity,
    Code,
    Ports(usize),
    Repo(usize), // the Repo slot now hosts the Skills widget; carries the skill index
}

/// The current screen.
pub enum View {
    Dashboard,
    Expanded(WidgetKind),
    Detail(Detail),
}

/// Per-widget UI state (selection, sort).
#[derive(Default)]
pub struct WidgetUiState {
    pub table: TableState,
    // reserved: sortable column headers (click/`s` to re-sort a widget's table).
    #[allow(dead_code)]
    pub sort_col: usize,
    #[allow(dead_code)]
    pub sort_desc: bool,
}

/// One row of the settings panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingItem {
    /// Single overview, or the grid of widgets.
    View,
    /// Show/hide (and reorder) the widget at this position in `SettingsUi::widgets`.
    Widget(usize),
    RepoOnly,
    Interactive,
    Codex,
    Grok,
    OrphanRows,
    HideFinished,
    StaleDays,
}

/// State of the open settings panel.
pub struct SettingsUi {
    /// Every widget with its on/off flag, in display order.
    pub widgets: Vec<(WidgetKind, bool)>,
    /// Index into [`SettingsUi::items`].
    pub cursor: usize,
    /// Outcome of the last save, shown at the bottom of the panel.
    pub status: String,
    /// Screen row -> item index, rebuilt each draw for mouse clicks.
    pub hit: Vec<(u16, usize)>,
    /// Columns the panel's rows span, for mouse hit-testing.
    pub hit_x: (u16, u16),
}

impl SettingsUi {
    pub fn items(&self) -> Vec<SettingItem> {
        let mut v = vec![SettingItem::View];
        v.extend((0..self.widgets.len()).map(SettingItem::Widget));
        v.extend([
            SettingItem::RepoOnly,
            SettingItem::Interactive,
            SettingItem::Codex,
            SettingItem::Grok,
            SettingItem::OrphanRows,
            SettingItem::HideFinished,
            SettingItem::StaleDays,
        ]);
        v
    }
    /// The item drawn at screen cell `(x, y)` in the last frame, if any.
    pub fn item_at(&self, x: u16, y: u16) -> Option<usize> {
        if !(self.hit_x.0..self.hit_x.1).contains(&x) {
            return None;
        }
        self.hit.iter().find(|(row, _)| *row == y).map(|(_, i)| *i)
    }
}

pub struct App {
    pub data: Arc<Mutex<DashboardData>>,
    /// Live config, shared with the refresh threads.
    pub cfg: Arc<Mutex<crate::config::Config>>,
    /// Where the settings panel saves (`None` = don't persist, e.g. in tests).
    pub cfg_path: Option<std::path::PathBuf>,
    /// The widgets to show, in order (mirrors `cfg`; the size band may trim it).
    pub visible: Vec<WidgetKind>,
    /// The settings panel, when open.
    pub settings: Option<SettingsUi>,
    pub view: View,
    pub focus: WidgetKind,
    pub ui: HashMap<WidgetKind, WidgetUiState>,
    pub rects: FrameRects,
    pub theme: Theme,
    pub should_quit: bool,
    pub show_help: bool,
    pub detail_scroll: u16,
    pub detail_table: TableState,
    pub last_wt_idx: Option<usize>,
    pub wt_detail: Option<crate::collect::git_detail::WorktreeDetail>,
    pub container_logs: Vec<String>,
    /// The `/` search: being typed, or confirmed and walked with `n` / `N`.
    pub search: Option<crate::search::Search>,
    /// A `g` was pressed and a second one will jump to the top (`gg`).
    pub pending_g: bool,
    /// `(screen row, overview row)` for each overview line drawn, for clicks.
    pub overview_hits: Vec<(u16, usize)>,
    /// Showing built-in data (`--demo`): never read from this machine.
    pub demo: bool,
}

impl App {
    /// Default config, nothing persisted (used by tests).
    pub fn new(theme: Theme) -> Self {
        App::with_config(theme, crate::config::Config::default(), None)
    }

    pub fn with_config(
        theme: Theme,
        cfg: crate::config::Config,
        cfg_path: Option<std::path::PathBuf>,
    ) -> Self {
        let visible = cfg.enabled_widgets();
        App {
            data: Arc::new(Mutex::new(DashboardData::default())),
            cfg: Arc::new(Mutex::new(cfg)),
            cfg_path,
            settings: None,
            view: View::Dashboard,
            focus: visible.first().copied().unwrap_or(WidgetKind::Worktrees),
            visible,
            ui: HashMap::new(),
            rects: FrameRects::default(),
            theme,
            should_quit: false,
            show_help: false,
            detail_scroll: 0,
            detail_table: TableState::default(),
            last_wt_idx: None,
            wt_detail: None,
            container_logs: Vec::new(),
            search: None,
            pending_g: false,
            overview_hits: Vec::new(),
            demo: false,
        }
    }
    /// The widgets focus can land on: what the last frame actually drew, or
    /// the configured set before the first draw.
    fn focusable(&self) -> Vec<WidgetKind> {
        if self.rects.widgets.is_empty() {
            self.visible.clone()
        } else {
            self.rects.widgets.iter().map(|(k, _)| *k).collect()
        }
    }
    pub fn focus_next(&mut self) {
        self.focus = WidgetKind::step(&self.focusable(), self.focus, true);
    }
    pub fn focus_prev(&mut self) {
        self.focus = WidgetKind::step(&self.focusable(), self.focus, false);
    }
    /// Open the settings panel on a snapshot of the current widget order.
    pub fn open_settings(&mut self) {
        let widgets = self.cfg.lock().unwrap().widget_order();
        self.settings = Some(SettingsUi {
            widgets,
            cursor: 0,
            status: String::new(),
            hit: Vec::new(),
            hit_x: (0, 0),
        });
    }
    /// Re-derive `visible` from the config and keep focus/view on a shown widget.
    pub fn sync_visible(&mut self) {
        self.visible = self.cfg.lock().unwrap().enabled_widgets();
        if !self.visible.contains(&self.focus) {
            self.focus = self.visible[0];
        }
        if matches!(self.view, View::Expanded(k) if !self.visible.contains(&k)) {
            self.view = View::Dashboard;
        }
    }
    pub fn expand_focused(&mut self) {
        self.view = View::Expanded(self.focus);
    }
    /// Pop one level: Diff -> Worktree detail -> Dashboard; everything else -> Dashboard.
    pub fn back(&mut self) {
        let cur = std::mem::replace(&mut self.view, View::Dashboard);
        self.view = match cur {
            View::Detail(Detail::Diff(_)) if self.last_wt_idx.is_some() => {
                View::Detail(Detail::Worktree)
            }
            View::Detail(Detail::CostModel(_)) => View::Detail(Detail::Cost),
            _ => View::Dashboard,
        };
    }

    /// The overview's rows, built from the current data.
    pub fn overview(&self) -> Vec<crate::collect::overview::Item> {
        let d = self.data.lock().unwrap();
        crate::collect::overview::build(&d.jobs, &d.worktrees, &d.open_prs)
    }

    pub fn ui_mut(&mut self, k: WidgetKind) -> &mut WidgetUiState {
        self.ui.entry(k).or_default()
    }
    pub fn focus_ui_mut(&mut self) -> &mut WidgetUiState {
        let k = self.focus;
        self.ui.entry(k).or_default()
    }
    pub fn ui_offset(&self, k: WidgetKind) -> usize {
        self.ui.get(&k).map(|u| u.table.offset()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expand_and_back() {
        let mut app = App::new(Theme::default());
        assert!(matches!(app.view, View::Dashboard));
        app.expand_focused();
        assert!(matches!(app.view, View::Expanded(_)));
        app.back();
        assert!(matches!(app.view, View::Dashboard));
    }
    #[test]
    fn focus_cycles_only_configured_widgets() {
        let cfg = crate::config::parse(r#"widgets = ["jobs", "worktrees"]"#);
        let mut app = App::with_config(Theme::default(), cfg, None);
        assert_eq!(app.focus, WidgetKind::Jobs); // first configured widget
        app.focus_next();
        assert_eq!(app.focus, WidgetKind::Worktrees);
        app.focus_next();
        assert_eq!(app.focus, WidgetKind::Jobs);
        app.focus_prev();
        assert_eq!(app.focus, WidgetKind::Worktrees);
    }
    #[test]
    fn sync_visible_rescues_focus_and_expanded_view() {
        let mut app = App::new(Theme::default());
        app.focus = WidgetKind::Docker;
        app.view = View::Expanded(WidgetKind::Docker);
        app.cfg.lock().unwrap().widgets = Some(vec!["jobs".into()]);
        app.sync_visible();
        assert_eq!(app.visible, vec![WidgetKind::Jobs]);
        assert_eq!(app.focus, WidgetKind::Jobs);
        assert!(matches!(app.view, View::Dashboard));
    }
    #[test]
    fn focus_next_wraps() {
        let mut app = App::new(Theme::default());
        let start = app.focus;
        for _ in 0..WidgetKind::all().len() {
            app.focus_next();
        }
        assert_eq!(app.focus, start);
    }
}

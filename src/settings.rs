//! Settings panel logic: key map, value cycling, and applying a change to the
//! live config. Rendering lives in `render/settings.rs`; this module does no
//! drawing and no data refresh, so it is unit-tested end to end.

use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use crate::app::{App, SettingItem};

/// Choices for "hide finished agents after" (hours; `0` = never).
pub const HIDE_FINISHED_HOURS: [u64; 6] = [0, 1, 6, 24, 72, 168];
/// Choices for "mark a worktree stale after" (days).
pub const STALE_DAYS: [u64; 6] = [1, 2, 3, 7, 14, 30];

/// Step `cur` to the neighbouring choice, wrapping. A hand-edited value that
/// isn't one of the choices moves to the nearest one in the direction pressed.
pub fn cycle(options: &[u64], cur: u64, forward: bool) -> u64 {
    if let Some(i) = options.iter().position(|&o| o == cur) {
        let n = options.len();
        return options[if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }];
    }
    let pick = if forward {
        options.iter().find(|&&o| o > cur).or(options.first())
    } else {
        options.iter().rev().find(|&&o| o < cur).or(options.last())
    };
    pick.copied().unwrap_or(cur)
}

/// `0` -> "never", `6` -> "6 hours", `72` -> "3 days".
pub fn hours_label(h: u64) -> String {
    match h {
        0 => "never".to_string(),
        1 => "1 hour".to_string(),
        h if h % 24 == 0 && h > 24 => format!("{} days", h / 24),
        h => format!("{h} hours"),
    }
}

/// `1` -> "1 day", `7` -> "7 days".
pub fn days_label(d: u64) -> String {
    if d == 1 {
        "1 day".to_string()
    } else {
        format!("{d} days")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    Up,
    Down,
    /// Space/Enter: flip a checkbox, or step a value forward.
    Toggle,
    /// ←/→: step a value (ignored on checkboxes).
    Prev,
    Next,
    /// Shift+K / Shift+J: reorder the widget under the cursor.
    MoveUp,
    MoveDown,
    Close,
    Quit,
    None,
}

/// Pure key -> action map for the open panel.
pub fn map_key(code: KeyCode, mods: KeyModifiers) -> SettingsAction {
    if code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL) {
        return SettingsAction::Quit;
    }
    match code {
        KeyCode::Esc | KeyCode::Char('s') | KeyCode::Char('q') => SettingsAction::Close,
        KeyCode::Up | KeyCode::Char('k') => SettingsAction::Up,
        KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => SettingsAction::Down,
        KeyCode::BackTab => SettingsAction::Up,
        KeyCode::Char('K') => SettingsAction::MoveUp,
        KeyCode::Char('J') => SettingsAction::MoveDown,
        KeyCode::Char(' ') | KeyCode::Enter => SettingsAction::Toggle,
        KeyCode::Left | KeyCode::Char('h') => SettingsAction::Prev,
        KeyCode::Right | KeyCode::Char('l') => SettingsAction::Next,
        _ => SettingsAction::None,
    }
}

/// What the caller should do after an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    /// The config changed: re-join agents/worktrees so the tables update now.
    pub changed: bool,
    /// A widget was switched on: gather its data instead of waiting for a tick.
    pub widget_enabled: bool,
}

/// Apply one action to the open panel. Any change is written into the shared
/// config immediately and saved to `app.cfg_path` (when set).
pub fn apply(app: &mut App, action: SettingsAction) -> Outcome {
    let mut out = Outcome::default();
    let Some(ui) = app.settings.as_mut() else {
        return out;
    };
    let items = ui.items();
    let cur = items[ui.cursor.min(items.len() - 1)];
    let mut note: Option<String> = None;

    match action {
        SettingsAction::Quit => app.should_quit = true,
        SettingsAction::Close => app.settings = None,
        SettingsAction::None => {}
        SettingsAction::Up => ui.cursor = ui.cursor.saturating_sub(1),
        SettingsAction::Down => ui.cursor = (ui.cursor + 1).min(items.len() - 1),
        SettingsAction::MoveUp | SettingsAction::MoveDown => {
            if let SettingItem::Widget(i) = cur {
                let j = if action == SettingsAction::MoveUp {
                    i.checked_sub(1)
                } else {
                    (i + 1 < ui.widgets.len()).then_some(i + 1)
                };
                if let Some(j) = j {
                    ui.widgets.swap(i, j);
                    ui.cursor = j; // the cursor rides along with the widget
                    out.changed = true;
                }
            }
        }
        SettingsAction::Toggle | SettingsAction::Prev | SettingsAction::Next => {
            let toggle = action == SettingsAction::Toggle;
            let forward = action != SettingsAction::Prev;
            let mut cfg = app.cfg.lock().unwrap();
            match cur {
                SettingItem::View => {
                    let on = !cfg.is_overview();
                    cfg.set_overview(on);
                    out.changed = true;
                    // The other view may need data that wasn't being gathered.
                    out.widget_enabled = true;
                }
                SettingItem::Widget(i) if toggle => {
                    let on = ui.widgets[i].1;
                    if on && ui.widgets.iter().filter(|(_, on)| *on).count() == 1 {
                        note = Some("at least one widget has to stay on".to_string());
                    } else {
                        ui.widgets[i].1 = !on;
                        out.changed = true;
                        out.widget_enabled = !on;
                    }
                }
                SettingItem::RepoOnly if toggle => {
                    cfg.agents.repo_only = !cfg.agents.repo_only;
                    out.changed = true;
                }
                SettingItem::Interactive if toggle => {
                    cfg.agents.interactive = !cfg.agents.interactive;
                    out.changed = true;
                }
                SettingItem::Codex if toggle => {
                    cfg.agents.codex = !cfg.agents.codex;
                    out.changed = true;
                }
                SettingItem::Grok if toggle => {
                    cfg.agents.grok = !cfg.agents.grok;
                    out.changed = true;
                }
                SettingItem::OrphanRows if toggle => {
                    cfg.agents.orphan_rows = !cfg.agents.orphan_rows;
                    out.changed = true;
                }
                SettingItem::HideFinished => {
                    cfg.agents.hide_finished_hours = cycle(
                        &HIDE_FINISHED_HOURS,
                        cfg.agents.hide_finished_hours,
                        forward,
                    );
                    out.changed = true;
                }
                SettingItem::StaleDays => {
                    cfg.worktrees.stale_days =
                        cycle(&STALE_DAYS, cfg.worktrees.stale_days, forward);
                    out.changed = true;
                }
                _ => {} // ←/→ on a checkbox
            }
        }
    }

    if out.changed {
        let snapshot = {
            let mut cfg = app.cfg.lock().unwrap();
            if let Some(ui) = app.settings.as_ref() {
                cfg.set_widget_order(&ui.widgets);
            }
            cfg.clone()
        };
        note = Some(match &app.cfg_path {
            Some(path) => match crate::config::save_settings(path, &snapshot) {
                Ok(()) => format!("saved to {}", tilde(path)),
                Err(e) => format!("not saved: {e}"),
            },
            None => "applied (not saved)".to_string(),
        });
        app.sync_visible();
    }
    if let (Some(ui), Some(note)) = (app.settings.as_mut(), note) {
        ui.status = note;
    }
    out
}

/// A path with the home directory abbreviated to `~`.
fn tilde(path: &std::path::Path) -> String {
    let s = path.display().to_string();
    match dirs::home_dir() {
        Some(home) => match s.strip_prefix(&home.display().to_string()) {
            Some(rest) => format!("~{rest}"),
            None => s,
        },
        None => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use crate::widget::WidgetKind;

    fn open() -> App {
        let mut app = App::new(Theme::default()); // no cfg_path: nothing written
        app.open_settings();
        app
    }

    fn goto(app: &mut App, item: SettingItem) {
        let ui = app.settings.as_mut().unwrap();
        ui.cursor = ui.items().iter().position(|&i| i == item).unwrap();
    }

    #[test]
    fn cycle_wraps_and_snaps_odd_values() {
        assert_eq!(cycle(&STALE_DAYS, 3, true), 7);
        assert_eq!(cycle(&STALE_DAYS, 30, true), 1); // wraps
        assert_eq!(cycle(&STALE_DAYS, 1, false), 30);
        // A hand-edited 5 isn't a choice: step to the neighbour in that direction.
        assert_eq!(cycle(&STALE_DAYS, 5, true), 7);
        assert_eq!(cycle(&STALE_DAYS, 5, false), 3);
        assert_eq!(cycle(&STALE_DAYS, 99, true), 1);
    }

    #[test]
    fn labels() {
        assert_eq!(hours_label(0), "never");
        assert_eq!(hours_label(1), "1 hour");
        assert_eq!(hours_label(24), "24 hours");
        assert_eq!(hours_label(72), "3 days");
        assert_eq!(days_label(1), "1 day");
        assert_eq!(days_label(14), "14 days");
    }

    #[test]
    fn maps_keys() {
        let k = |c| map_key(c, KeyModifiers::NONE);
        assert_eq!(k(KeyCode::Char(' ')), SettingsAction::Toggle);
        assert_eq!(k(KeyCode::Char('J')), SettingsAction::MoveDown);
        assert_eq!(k(KeyCode::Char('j')), SettingsAction::Down);
        assert_eq!(k(KeyCode::Esc), SettingsAction::Close);
        assert_eq!(k(KeyCode::Char('q')), SettingsAction::Close); // q closes, doesn't quit
        assert_eq!(
            map_key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            SettingsAction::Quit
        );
    }

    #[test]
    fn hiding_widgets_updates_the_dashboard_and_config() {
        let mut app = open();
        // Turn everything off except Worktrees (index 0) and Jobs (index 1).
        for i in 2..WidgetKind::all().len() {
            goto(&mut app, SettingItem::Widget(i));
            let out = apply(&mut app, SettingsAction::Toggle);
            assert!(out.changed && !out.widget_enabled);
        }
        assert_eq!(app.visible, vec![WidgetKind::Worktrees, WidgetKind::Jobs]);
        assert_eq!(
            app.cfg.lock().unwrap().widgets,
            Some(vec!["worktrees".to_string(), "jobs".to_string()])
        );
        // Turning one back on reports it so its data can be fetched right away.
        goto(&mut app, SettingItem::Widget(2));
        assert!(apply(&mut app, SettingsAction::Toggle).widget_enabled);
        assert_eq!(app.visible.len(), 3);
    }

    #[test]
    fn the_last_widget_cannot_be_hidden() {
        let mut app = open();
        for i in 1..WidgetKind::all().len() {
            goto(&mut app, SettingItem::Widget(i));
            apply(&mut app, SettingsAction::Toggle);
        }
        goto(&mut app, SettingItem::Widget(0));
        let out = apply(&mut app, SettingsAction::Toggle);
        assert!(!out.changed);
        assert_eq!(app.visible, vec![WidgetKind::Worktrees]);
        assert!(app
            .settings
            .as_ref()
            .unwrap()
            .status
            .contains("at least one"));
    }

    #[test]
    fn reordering_moves_the_widget_and_the_cursor() {
        let mut app = open();
        goto(&mut app, SettingItem::Widget(1)); // Jobs
        assert!(apply(&mut app, SettingsAction::MoveUp).changed);
        assert_eq!(app.visible[..2], [WidgetKind::Jobs, WidgetKind::Worktrees]);
        assert_eq!(app.settings.as_ref().unwrap().cursor, 0);
        // Already first: moving up again is a no-op, not a wrap.
        assert!(!apply(&mut app, SettingsAction::MoveUp).changed);
        // Reordering only applies to widget rows.
        goto(&mut app, SettingItem::RepoOnly);
        assert!(!apply(&mut app, SettingsAction::MoveDown).changed);
    }

    #[test]
    fn toggles_and_values_write_through_to_config() {
        let mut app = open();
        goto(&mut app, SettingItem::OrphanRows);
        apply(&mut app, SettingsAction::Toggle);
        goto(&mut app, SettingItem::RepoOnly);
        apply(&mut app, SettingsAction::Next); // arrows don't flip checkboxes
        goto(&mut app, SettingItem::StaleDays);
        apply(&mut app, SettingsAction::Next);
        goto(&mut app, SettingItem::HideFinished);
        apply(&mut app, SettingsAction::Prev); // never -> 7 days (wraps)
        let cfg = app.cfg.lock().unwrap().clone();
        assert!(!cfg.agents.orphan_rows);
        assert!(!cfg.agents.repo_only);
        assert_eq!(cfg.worktrees.stale_days, 7);
        assert_eq!(cfg.agents.hide_finished_hours, 168);
    }

    #[test]
    fn cursor_stays_in_bounds_and_close_dismisses() {
        let mut app = open();
        apply(&mut app, SettingsAction::Up);
        assert_eq!(app.settings.as_ref().unwrap().cursor, 0);
        for _ in 0..50 {
            apply(&mut app, SettingsAction::Down);
        }
        let ui = app.settings.as_ref().unwrap();
        assert_eq!(ui.cursor, ui.items().len() - 1);
        apply(&mut app, SettingsAction::Close);
        assert!(app.settings.is_none());
        assert!(!app.should_quit);
    }

    #[test]
    fn saves_to_disk_preserving_other_keys() {
        let dir = std::env::temp_dir().join(format!("cockpit-settings-{}", std::process::id()));
        let path = dir.join("nested").join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "# mine\n[rate_limit]\nplan = \"max5x\"\n").unwrap();

        let cfg = crate::config::parse(&std::fs::read_to_string(&path).unwrap());
        let mut app = App::with_config(Theme::default(), cfg, Some(path.clone()));
        app.open_settings();
        goto(&mut app, SettingItem::Widget(8));
        apply(&mut app, SettingsAction::Toggle);
        assert!(app
            .settings
            .as_ref()
            .unwrap()
            .status
            .starts_with("saved to"));

        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("# mine"));
        let reloaded = crate::config::parse(&body);
        assert_eq!(reloaded.rate_limit.plan.as_deref(), Some("max5x"));
        assert_eq!(reloaded.enabled_widgets().len(), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

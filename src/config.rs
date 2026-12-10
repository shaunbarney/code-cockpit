//! User configuration: `code-cockpit.toml` (CWD) or `~/.config/code-cockpit/config.toml`
//! (the pre-rename `claude-cockpit` names are still read as fallbacks).
use serde::Deserialize;

use crate::widget::WidgetKind;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct EndpointSpec {
    pub label: String,
    #[serde(default = "default_host")]
    pub host: String,
    pub port: u16,
}
fn default_host() -> String {
    "127.0.0.1".to_string()
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub endpoints: Vec<EndpointSpec>,
    /// Auto-discover endpoints from docker-compose / Dockerfile port mappings
    /// in the repo (in addition to any `[[endpoints]]`). Defaults to `true`.
    #[serde(default = "default_true")]
    pub discover_endpoints: bool,
    /// Optional rate-limit caps for the Rate widget gauges. Any field left
    /// unset auto-scales to your own observed peak instead.
    #[serde(default)]
    pub rate_limit: RateLimit,
    /// `"overview"` shows everything about your agents in one table; anything
    /// else (the default) shows the `widgets` grid.
    #[serde(default)]
    pub view: String,
    /// Widgets to show, in display + Tab order (e.g. `["jobs", "worktrees"]`).
    /// Unset shows every widget. Edited live from the in-app settings panel (`s`).
    #[serde(default)]
    pub widgets: Option<Vec<String>>,
    /// What the Jobs widget lists.
    #[serde(default)]
    pub agents: AgentsCfg,
    /// How the Worktrees widget classifies a worktree's stage.
    #[serde(default)]
    pub worktrees: WorktreesCfg,
}

/// `[agents]` — which agents the Jobs widget lists.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentsCfg {
    /// Hide background agents that belong to other repositories.
    pub repo_only: bool,
    /// Also list interactive Claude Code sessions running inside this repo.
    pub interactive: bool,
    /// Also list OpenAI Codex CLI sessions (`~/.codex/sessions`).
    pub codex: bool,
    /// Also list Grok Build sessions (`~/.grok/sessions`).
    pub grok: bool,
    /// Add a "no agent" row for every worktree nothing is working on.
    pub orphan_rows: bool,
    /// Drop done/failed/stopped agents this many hours after they finished
    /// (`0` = keep them listed forever).
    pub hide_finished_hours: u64,
}

impl Default for AgentsCfg {
    fn default() -> Self {
        AgentsCfg {
            repo_only: false,
            interactive: true,
            codex: true,
            grok: true,
            orphan_rows: true,
            hide_finished_hours: 0,
        }
    }
}

/// `[worktrees]` — stage classification knobs.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorktreesCfg {
    /// A worktree with unmerged work and no live agent is "stale" once nothing
    /// (commit, file edit, agent update) has touched it for this many days.
    pub stale_days: u64,
    /// Ask GitHub (via `gh`) whether each branch has an open pull request.
    pub pull_requests: bool,
}

impl Default for WorktreesCfg {
    fn default() -> Self {
        WorktreesCfg {
            stale_days: 3,
            pull_requests: true,
        }
    }
}

/// Known rate-limit caps. All optional — unset fields auto-scale to the
/// busiest window observed in your local usage history.
///
/// The Claude Code subscription limit is measured in **prompts per rolling
/// 5-hour window**, so set `plan` (or `prompts_5h`) for a true gauge. The API
/// per-minute limit that bites first is **OTPM** (output tokens/min).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct RateLimit {
    /// Subscription plan: `"pro"`, `"max5x"`, or `"max20x"` — sets the 5-hour
    /// prompt cap (~20 / ~100 / ~400). Plan can't be detected locally; run
    /// `/status` in Claude Code if unsure. Ignored if `prompts_5h` is set.
    pub plan: Option<String>,
    /// Explicit prompt cap for the rolling 5-hour window (overrides `plan`).
    pub prompts_5h: Option<u64>,
    /// Output tokens per minute (OTPM) cap.
    pub output_per_min: Option<u64>,
}

/// Approximate 5-hour prompt cap and display label for a configured plan name.
/// Figures are post-2026-05-06 doubling and approximate — Anthropic tunes them.
pub fn plan_prompt_cap(plan: &str) -> Option<(u64, &'static str)> {
    match plan.to_lowercase().replace([' ', '_', '-'], "").as_str() {
        "pro" => Some((20, "Pro")),
        "max5x" | "max5" | "max" => Some((100, "Max 5x")),
        "max20x" | "max20" => Some((400, "Max 20x")),
        _ => None,
    }
}

fn default_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Config {
            endpoints: Vec::new(),
            discover_endpoints: true,
            rate_limit: RateLimit::default(),
            view: String::new(),
            widgets: None,
            agents: AgentsCfg::default(),
            worktrees: WorktreesCfg::default(),
        }
    }
}

impl Config {
    /// Every widget paired with whether it's shown: the enabled ones first, in
    /// configured order, then the hidden ones in default order. Unknown or
    /// duplicate names are ignored; an unset/empty/all-invalid list means "all".
    pub fn widget_order(&self) -> Vec<(WidgetKind, bool)> {
        let mut on: Vec<WidgetKind> = Vec::new();
        for name in self.widgets.iter().flatten() {
            if let Some(k) = WidgetKind::from_key(name) {
                if !on.contains(&k) {
                    on.push(k);
                }
            }
        }
        if on.is_empty() {
            return WidgetKind::all().iter().map(|&k| (k, true)).collect();
        }
        let mut out: Vec<(WidgetKind, bool)> = on.iter().map(|&k| (k, true)).collect();
        out.extend(
            WidgetKind::all()
                .iter()
                .filter(|k| !on.contains(k))
                .map(|&k| (k, false)),
        );
        out
    }

    /// Whether the single-table overview is the chosen view.
    pub fn is_overview(&self) -> bool {
        self.view.trim().eq_ignore_ascii_case("overview")
    }

    pub fn set_overview(&mut self, on: bool) {
        self.view = if on { "overview" } else { "widgets" }.to_string();
    }

    /// The widgets on screen: just the overview in that view, else the chosen
    /// grid (never empty).
    pub fn enabled_widgets(&self) -> Vec<WidgetKind> {
        if self.is_overview() {
            vec![WidgetKind::Overview]
        } else {
            self.grid_widgets()
        }
    }

    /// The widgets chosen for the grid view, in display order (never empty).
    pub fn grid_widgets(&self) -> Vec<WidgetKind> {
        self.widget_order()
            .into_iter()
            .filter(|(_, on)| *on)
            .map(|(k, _)| k)
            .collect()
    }

    /// Store a new selection/order (as produced by the settings panel).
    pub fn set_widget_order(&mut self, order: &[(WidgetKind, bool)]) {
        self.widgets = Some(
            order
                .iter()
                .filter(|(_, on)| *on)
                .map(|(k, _)| k.key().to_string())
                .collect(),
        );
    }
}

/// Parse a TOML config body; returns default on any parse error.
pub fn parse(toml_str: &str) -> Config {
    toml::from_str(toml_str).unwrap_or_default()
}

/// Personal config, relative to the home directory.
const HOME_CONFIG: &str = ".config/code-cockpit/config.toml";
/// Where the config lived before the rename to code-cockpit; still read.
const LEGACY_HOME_CONFIG: &str = ".config/claude-cockpit/config.toml";

/// Candidate config paths, in priority order: the repo's own file, then the
/// personal one. Each pre-rename `claude-cockpit` name is still honoured,
/// after its new name.
fn candidate_paths() -> Vec<std::path::PathBuf> {
    let mut v = vec![
        std::path::PathBuf::from("code-cockpit.toml"),
        std::path::PathBuf::from("claude-cockpit.toml"),
    ];
    if let Some(home) = dirs::home_dir() {
        v.push(home.join(HOME_CONFIG));
        v.push(home.join(LEGACY_HOME_CONFIG));
    }
    v
}

/// Load config from the first existing candidate path; default if none.
pub fn load() -> Config {
    load_with_path().0
}

/// Like [`load`], but also returns the file the settings panel should write
/// back to: the file that was loaded, else `~/.config/code-cockpit/config.toml`
/// (`None` only when there's no home directory to put one in).
pub fn load_with_path() -> (Config, Option<std::path::PathBuf>) {
    for p in candidate_paths() {
        if let Ok(s) = std::fs::read_to_string(&p) {
            return (parse(&s), Some(p));
        }
    }
    (
        Config::default(),
        dirs::home_dir().map(|h| h.join(HOME_CONFIG)),
    )
}

/// Rewrite the panel-managed keys (`widgets`, `[agents]`, `[worktrees]`) in a
/// TOML body, leaving everything else — endpoints, rate limits, comments —
/// exactly as the user wrote it. Errors (rather than clobbering) if the
/// existing body isn't valid TOML.
pub fn apply_settings(existing: &str, cfg: &Config) -> Result<String, String> {
    use toml_edit::{value, Array, DocumentMut, Item};
    let mut doc: DocumentMut = existing
        .parse()
        .map_err(|e| format!("config has a syntax error, not saved: {e}"))?;

    let mut arr = Array::new();
    for k in cfg.grid_widgets() {
        arr.push(k.key());
    }
    doc["widgets"] = value(arr);
    if !cfg.view.is_empty() {
        doc["view"] = value(cfg.view.as_str());
    }

    for name in ["agents", "worktrees"] {
        if !doc.get(name).is_some_and(Item::is_table_like) {
            doc[name] = toml_edit::table();
        }
    }
    doc["agents"]["repo_only"] = value(cfg.agents.repo_only);
    doc["agents"]["interactive"] = value(cfg.agents.interactive);
    doc["agents"]["codex"] = value(cfg.agents.codex);
    doc["agents"]["grok"] = value(cfg.agents.grok);
    doc["agents"]["orphan_rows"] = value(cfg.agents.orphan_rows);
    doc["agents"]["hide_finished_hours"] = value(cfg.agents.hide_finished_hours as i64);
    doc["worktrees"]["stale_days"] = value(cfg.worktrees.stale_days as i64);
    Ok(doc.to_string())
}

/// Persist the panel-managed settings to `path` (creating it and its parent
/// directory if needed), preserving the rest of the file.
pub fn save_settings(path: &std::path::Path, cfg: &Config) -> Result<(), String> {
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let body = apply_settings(&existing, cfg)?;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(path, body).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_names_win_and_pre_rename_paths_are_still_read() {
        let names: Vec<String> = candidate_paths()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names[0], "code-cockpit.toml");
        assert_eq!(names[1], "claude-cockpit.toml");
        if names.len() == 4 {
            assert!(names[2].ends_with(".config/code-cockpit/config.toml"));
            assert!(names[3].ends_with(".config/claude-cockpit/config.toml"));
        }
    }
    #[test]
    fn overview_view_replaces_the_grid_but_keeps_the_chosen_widgets() {
        let mut cfg = parse("view = \"overview\"\nwidgets = [\"jobs\", \"worktrees\"]\n");
        assert_eq!(cfg.enabled_widgets(), vec![WidgetKind::Overview]);
        let saved = apply_settings("", &cfg).unwrap();
        assert_eq!(
            parse(&saved).grid_widgets(),
            vec![WidgetKind::Jobs, WidgetKind::Worktrees]
        );
        assert!(parse(&saved).is_overview());
        cfg.set_overview(false);
        assert_eq!(cfg.enabled_widgets().len(), 2);
    }
    #[test]
    fn parses_endpoints() {
        let cfg = parse(
            r#"
            [[endpoints]]
            label = "frontend"
            port = 3000
            [[endpoints]]
            label = "backend"
            host = "localhost"
            port = 8080
        "#,
        );
        assert_eq!(cfg.endpoints.len(), 2);
        assert_eq!(cfg.endpoints[0].label, "frontend");
        assert_eq!(cfg.endpoints[0].host, "127.0.0.1"); // default
        assert_eq!(cfg.endpoints[1].host, "localhost");
        assert_eq!(cfg.endpoints[1].port, 8080);
    }
    #[test]
    fn empty_is_default() {
        assert_eq!(parse(""), Config::default());
        assert_eq!(parse("garbage = ["), Config::default()); // parse error -> default
    }
    #[test]
    fn widgets_default_to_all_and_respect_order() {
        use WidgetKind::*;
        assert_eq!(parse("").enabled_widgets(), WidgetKind::all().to_vec());
        let cfg = parse(r#"widgets = ["jobs", "worktrees", "bogus", "jobs"]"#);
        assert_eq!(cfg.enabled_widgets(), vec![Jobs, Worktrees]);
        // Hidden widgets follow, in default order, so the panel can list them.
        let order = cfg.widget_order();
        assert_eq!(order.len(), WidgetKind::all().len());
        assert_eq!(order[2], (Cost, false));
        // An empty / all-invalid list can't blank the dashboard.
        assert_eq!(
            parse("widgets = []").enabled_widgets().len(),
            WidgetKind::all().len()
        );
    }
    #[test]
    fn agent_and_worktree_knobs_parse_with_defaults() {
        let d = parse("");
        assert!(d.agents.interactive && d.agents.orphan_rows && !d.agents.repo_only);
        assert!(d.agents.codex && d.agents.grok);
        assert_eq!(d.agents.hide_finished_hours, 0);
        assert_eq!(d.worktrees.stale_days, 3);
        let c = parse("[agents]\nrepo_only = true\n[worktrees]\nstale_days = 7");
        assert!(c.agents.repo_only && c.agents.interactive); // unset keys keep defaults
        assert_eq!(c.worktrees.stale_days, 7);
    }
    #[test]
    fn apply_settings_preserves_the_rest_of_the_file() {
        let existing = "# my ports\ndiscover_endpoints = false\n\n[[endpoints]]\nlabel = \"web\" # keep me\nport = 3000\n\n[rate_limit]\nplan = \"max5x\"\n";
        let mut cfg = parse(existing);
        cfg.set_widget_order(&[
            (WidgetKind::Jobs, true),
            (WidgetKind::Worktrees, true),
            (WidgetKind::Cost, false),
        ]);
        cfg.agents.orphan_rows = false;
        cfg.worktrees.stale_days = 7;
        let out = apply_settings(existing, &cfg).unwrap();
        assert!(out.contains("# my ports") && out.contains("# keep me"));
        // Round-trips to exactly the config we saved.
        assert_eq!(parse(&out), cfg);
        // Saving twice is stable (keys are updated in place, not appended).
        assert_eq!(apply_settings(&out, &cfg).unwrap(), out);
    }
    #[test]
    fn apply_settings_refuses_to_clobber_broken_toml() {
        assert!(apply_settings("garbage = [", &Config::default()).is_err());
        // ...but starts cleanly from an empty/new file.
        let out = apply_settings("", &Config::default()).unwrap();
        assert_eq!(parse(&out).enabled_widgets().len(), WidgetKind::all().len());
    }
    #[test]
    fn discover_endpoints_defaults_on_and_is_toggleable() {
        assert!(parse("").discover_endpoints); // default true
        assert!(!parse("discover_endpoints = false").discover_endpoints);
    }
}

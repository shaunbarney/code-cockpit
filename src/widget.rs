//! Widget identity + focus order.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetKind {
    /// Agents, worktrees and PRs in one table (the `overview` view). Not part
    /// of [`WidgetKind::all`]: it replaces the grid rather than joining it.
    Overview,
    Worktrees,
    Jobs,
    Cost,
    Activity,
    Code,
    Docker,
    Ports,
    Procs,
    Repo,
}

impl WidgetKind {
    pub fn all() -> &'static [WidgetKind] {
        use WidgetKind::*;
        &[
            Worktrees, Jobs, Cost, Activity, Code, Docker, Ports, Procs, Repo,
        ]
    }
    #[allow(dead_code)]
    pub fn title(self) -> &'static str {
        match self {
            WidgetKind::Overview => "Overview",
            WidgetKind::Worktrees => "Worktrees",
            WidgetKind::Jobs => "Jobs",
            WidgetKind::Cost => "Cost",
            WidgetKind::Activity => "Rate",
            WidgetKind::Code => "Code",
            WidgetKind::Docker => "Docker",
            WidgetKind::Ports => "Ports",
            WidgetKind::Procs => "Tools",
            WidgetKind::Repo => "Skills",
        }
    }
    /// Stable config slug (the name used in `widgets = [...]`). Follows the
    /// *displayed* title, not the historical variant name.
    pub fn key(self) -> &'static str {
        match self {
            WidgetKind::Overview => "overview",
            WidgetKind::Worktrees => "worktrees",
            WidgetKind::Jobs => "jobs",
            WidgetKind::Cost => "cost",
            WidgetKind::Activity => "rate",
            WidgetKind::Code => "code",
            WidgetKind::Docker => "docker",
            WidgetKind::Ports => "ports",
            WidgetKind::Procs => "tools",
            WidgetKind::Repo => "skills",
        }
    }
    /// Parse a config slug (case-insensitive; accepts the variant-name aliases).
    pub fn from_key(s: &str) -> Option<WidgetKind> {
        Some(match s.trim().to_lowercase().as_str() {
            "overview" => WidgetKind::Overview,
            "worktrees" | "worktree" => WidgetKind::Worktrees,
            "jobs" | "agents" => WidgetKind::Jobs,
            "cost" => WidgetKind::Cost,
            "rate" | "activity" => WidgetKind::Activity,
            "code" => WidgetKind::Code,
            "docker" => WidgetKind::Docker,
            "ports" => WidgetKind::Ports,
            "tools" | "procs" => WidgetKind::Procs,
            "skills" | "repo" => WidgetKind::Repo,
            _ => return None,
        })
    }
    /// Step focus through `list` (the widgets actually on screen), wrapping.
    /// A `cur` that isn't in the list lands on the first entry.
    pub fn step(list: &[WidgetKind], cur: WidgetKind, forward: bool) -> WidgetKind {
        if list.is_empty() {
            return cur;
        }
        let Some(i) = list.iter().position(|&k| k == cur) else {
            return list[0];
        };
        let n = list.len();
        list[if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }]
    }
    pub fn next(self) -> WidgetKind {
        WidgetKind::step(WidgetKind::all(), self, true)
    }
    pub fn prev(self) -> WidgetKind {
        WidgetKind::step(WidgetKind::all(), self, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_cycles_all() {
        let all = WidgetKind::all();
        assert_eq!(all.first().copied(), Some(WidgetKind::Worktrees));
        let mut k = WidgetKind::Worktrees;
        for _ in 0..all.len() {
            k = k.next();
        }
        assert_eq!(k, WidgetKind::Worktrees);
    }
    #[test]
    fn keys_round_trip_and_aliases() {
        for &k in WidgetKind::all() {
            assert_eq!(WidgetKind::from_key(k.key()), Some(k));
        }
        assert_eq!(WidgetKind::from_key(" Agents "), Some(WidgetKind::Jobs));
        assert_eq!(WidgetKind::from_key("nope"), None);
    }
    #[test]
    fn step_cycles_only_the_given_list() {
        use WidgetKind::*;
        let shown = [Jobs, Worktrees];
        assert_eq!(WidgetKind::step(&shown, Jobs, true), Worktrees);
        assert_eq!(WidgetKind::step(&shown, Worktrees, true), Jobs);
        assert_eq!(WidgetKind::step(&shown, Jobs, false), Worktrees);
        // Focus on a hidden widget snaps to the first visible one.
        assert_eq!(WidgetKind::step(&shown, Cost, true), Jobs);
    }
    #[test]
    fn titles_present() {
        assert_eq!(WidgetKind::Cost.title(), "Cost");
    }
}

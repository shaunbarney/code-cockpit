//! Colour theme. Single source of truth — widgets never hardcode colours.
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone)]
pub struct Theme {
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
    pub dim: Color,
    /// The terminal's default foreground.
    pub fg: Color,
    pub focus_border: Color,
}
impl Default for Theme {
    fn default() -> Self {
        Theme {
            accent: Color::Rgb(0x7C, 0x5C, 0xFF),
            ok: Color::Green,
            warn: Color::Yellow,
            err: Color::Red,
            dim: Color::DarkGray,
            fg: Color::Reset,
            focus_border: Color::Rgb(0x7C, 0x5C, 0xFF),
        }
    }
}
impl Theme {
    pub fn title(&self) -> Style {
        Style::new().fg(self.accent).add_modifier(Modifier::BOLD)
    }
    pub fn dim_style(&self) -> Style {
        Style::new().fg(self.dim)
    }
    /// Colour for an agent's stage: yellow wants you, green is running,
    /// red failed, grey is over.
    pub fn agent(&self, s: crate::collect::jobs::AgentStage) -> Color {
        use crate::collect::jobs::AgentStage::*;
        match s {
            NeedsYou => self.warn,
            Working => self.ok,
            Idle => self.accent,
            Failed => self.err,
            Done | Stopped | NoAgent => self.dim,
        }
    }
    /// Colour for a worktree's stage. Red is reserved for *stale* — unmerged
    /// work nobody is on — because that's the one to go and deal with; merged
    /// and empty worktrees are merely grey.
    pub fn stage(&self, s: crate::collect::git::Stage) -> Color {
        use crate::collect::git::Stage::*;
        match s {
            NeedsYou => self.warn,
            Working => self.ok,
            Review => self.accent,
            Parked => self.fg,
            Stale => self.err,
            Merged | Empty => self.dim,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_colors_distinct() {
        let t = Theme::default();
        assert_ne!(t.ok, t.err);
        assert_ne!(t.warn, t.err);
        assert_eq!(t.accent, Color::Rgb(0x7C, 0x5C, 0xFF));
    }
}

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
    /// Brand-ish colours for each agent tool's badge.
    pub claude: Color,
    pub codex: Color,
    pub grok: Color,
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
            // Claude's clay, a cool blue for Codex, silver for Grok.
            claude: Color::Rgb(0xD9, 0x77, 0x57),
            codex: Color::Rgb(0x6C, 0xB6, 0xFF),
            grok: Color::Rgb(0xC8, 0xC8, 0xD0),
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
    /// Colour for an open PR: green can be merged, red is broken, yellow wants
    /// something from you, grey is just waiting.
    pub fn pr(&self, s: crate::collect::prs::PrState) -> Color {
        use crate::collect::prs::PrState::*;
        match s {
            Ready => self.ok,
            Failing | Conflicts => self.err,
            Unpushed | ChangesRequested => self.warn,
            NeedsReview => self.accent,
            Running | Draft => self.dim,
        }
    }
    /// Text matched by the `/` search (overrides the selected row's reverse).
    pub fn search_match(&self) -> Style {
        Style::new()
            .fg(Color::Black)
            .bg(self.warn)
            .remove_modifier(Modifier::REVERSED)
    }
    /// Table header rows: quiet, so the data reads first.
    pub fn header(&self) -> Style {
        Style::new().fg(self.dim).add_modifier(Modifier::BOLD)
    }
    /// A tool's badge glyph and colour: `✻` Claude Code, `◎` Codex, `✕` Grok.
    pub fn tool_badge(&self, t: crate::collect::jobs::Tool) -> (&'static str, Color) {
        use crate::collect::jobs::Tool::*;
        match t {
            Claude => ("✻", self.claude),
            Codex => ("◎", self.codex),
            Grok => ("✕", self.grok),
        }
    }
    /// Badge colour for a "Created in" label (`Cursor` shares Grok's, its successor).
    pub fn created_in(&self, label: &str) -> Color {
        match label {
            "Claude Code" => self.claude,
            "Codex" => self.codex,
            "Grok Build" | "Cursor" => self.grok,
            _ => self.dim,
        }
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

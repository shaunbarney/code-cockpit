//! Colour theme. Single source of truth — widgets never hardcode colours.
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone)]
pub struct Theme {
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
    pub dim: Color,
    /// Muted text on the selected row.
    pub dim_selected: Color,
    /// The terminal's default foreground.
    pub fg: Color,
    pub focus_border: Color,
    /// A frame that only needs to be there, not to be looked at.
    pub border: Color,
    /// Placeholders for "nothing here".
    pub faint: Color,
    /// Brand-ish colours for each agent tool's badge.
    pub claude: Color,
    pub codex: Color,
    pub grok: Color,
}
impl Default for Theme {
    fn default() -> Self {
        Theme {
            // Softened hues: still unmistakable, easy to look at all day.
            accent: Color::Rgb(0xA6, 0x97, 0xF2),
            ok: Color::Rgb(0x93, 0xCE, 0x8F),
            warn: Color::Rgb(0xE8, 0xC4, 0x7C),
            err: Color::Rgb(0xE6, 0x8C, 0x8C),
            // A fixed mid grey: many terminals draw "dark grey" so faintly
            // that it can't be read.
            dim: Color::Rgb(0x92, 0x97, 0xA8),
            dim_selected: Color::Rgb(0xBD, 0xC1, 0xCF),
            fg: Color::Reset,
            focus_border: Color::Rgb(0xA6, 0x97, 0xF2),
            border: Color::Rgb(0x47, 0x4B, 0x61),
            faint: Color::Rgb(0x66, 0x6A, 0x7E),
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
    /// The selected overview row: a tinted bar that keeps each cell's colour.
    pub fn selection(&self) -> Style {
        Style::new()
            .bg(Color::Rgb(0x35, 0x2D, 0x5C))
            .add_modifier(Modifier::BOLD)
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
        assert_eq!(t.accent, Color::Rgb(0xA6, 0x97, 0xF2));
    }
}

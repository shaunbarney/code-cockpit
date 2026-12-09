//! Responsive grid engine: size bands, widget placement, frame hit map.

use crate::widget::WidgetKind;
use ratatui::layout::{Constraint, Layout, Position, Rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    TooSmall,
    Compact,
    Medium,
    Wide,
}

pub fn band(a: Rect) -> Band {
    if a.width < 70 || a.height < 18 {
        return Band::TooSmall;
    }
    match a.width {
        70..=109 => Band::Compact,
        110..=169 => Band::Medium,
        _ => Band::Wide,
    }
}

/// Grid columns for `n` widgets in band `b`. A short list gets fewer, wider
/// columns than the band allows: one or two widgets stack full-width (tables
/// need the room for their columns), up to four form a 2-wide grid.
pub fn cols_for(b: Band, n: usize) -> usize {
    let by_band = match b {
        Band::Compact => 1,
        Band::Medium => 2,
        Band::Wide => 3,
        Band::TooSmall => 1,
    };
    let by_count = match n {
        0..=2 => 1,
        3..=4 => 2,
        _ => 3,
    };
    by_band.min(by_count)
}

/// The widgets to draw in band `b`: the user's enabled list, in their order,
/// trimmed to what the band has room for (3 / 6 / all).
pub fn widgets_for(b: Band, enabled: &[WidgetKind]) -> Vec<WidgetKind> {
    let cap = match b {
        Band::Compact => 3,
        Band::Medium => 6,
        Band::Wide => usize::MAX,
        Band::TooSmall => 0,
    };
    enabled.iter().copied().take(cap).collect()
}

/// Place `kinds` into a `cols`-wide grid within `area`.
pub fn place(area: Rect, kinds: &[WidgetKind], cols: usize) -> Vec<(WidgetKind, Rect)> {
    if kinds.is_empty() || cols == 0 {
        return vec![];
    }
    let rows = kinds.len().div_ceil(cols);
    let row_rects = Layout::vertical(vec![Constraint::Fill(1); rows]).split(area);
    let mut out = Vec::with_capacity(kinds.len());
    for (r, chunk) in kinds.chunks(cols).enumerate() {
        let cell_rects =
            Layout::horizontal(vec![Constraint::Fill(1); chunk.len()]).split(row_rects[r]);
        for (c, &kind) in chunk.iter().enumerate() {
            out.push((kind, cell_rects[c]));
        }
    }
    out
}

/// Stack `kinds` in one column, giving each the height it asks for (`wants`,
/// in terminal rows; `None` = no preference). When everything fits, the last
/// widget soaks up the spare room. When it doesn't, the room is shared fairly:
/// everyone gets up to an equal slice first, and what's left goes to whoever
/// is still short, so a long table can't starve a short one (or vice versa).
pub fn place_stacked(
    area: Rect,
    kinds: &[WidgetKind],
    wants: &[Option<u16>],
) -> Vec<(WidgetKind, Rect)> {
    const MIN: u16 = 5;
    let n = kinds.len();
    if n == 0 {
        return vec![];
    }
    let ask: Vec<u16> = (0..n)
        .map(|i| {
            wants
                .get(i)
                .copied()
                .flatten()
                .unwrap_or(area.height / n as u16)
        })
        .map(|h| h.max(MIN))
        .collect();
    let mut give = ask.clone();
    if ask.iter().sum::<u16>() > area.height {
        let slice = (area.height / n as u16).max(MIN);
        give = ask.iter().map(|&a| a.min(slice)).collect();
        let mut spare = area.height.saturating_sub(give.iter().sum());
        while spare > 0 {
            // The widget furthest short of what it asked for gets the next row.
            let Some(i) = (0..n)
                .filter(|&i| give[i] < ask[i])
                .max_by_key(|&i| ask[i] - give[i])
            else {
                break;
            };
            give[i] += 1;
            spare -= 1;
        }
    } else if let Some(last) = give.last_mut() {
        *last += area.height - ask.iter().sum::<u16>();
    }
    let mut y = area.y;
    kinds
        .iter()
        .zip(give)
        .map(|(&k, h)| {
            let h = h.min(area.y + area.height - y);
            let r = Rect {
                x: area.x,
                y,
                width: area.width,
                height: h,
            };
            y += h;
            (k, r)
        })
        .collect()
}

/// The last frame's hit map for mouse routing.
#[derive(Default, Clone)]
pub struct FrameRects {
    pub widgets: Vec<(WidgetKind, Rect)>,
    pub table_inner: Option<Rect>,
    pub table_offset: usize,
}

impl FrameRects {
    pub fn widget_at(&self, pos: Position) -> Option<WidgetKind> {
        self.widgets
            .iter()
            .find(|(_, r)| r.contains(pos))
            .map(|(k, _)| *k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(w: u16, h: u16) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        }
    }
    #[test]
    fn bands() {
        assert_eq!(band(r(60, 40)), Band::TooSmall);
        assert_eq!(band(r(100, 10)), Band::TooSmall);
        assert_eq!(band(r(90, 30)), Band::Compact);
        assert_eq!(band(r(130, 40)), Band::Medium);
        assert_eq!(band(r(200, 50)), Band::Wide);
    }
    #[test]
    fn default_selection_keeps_the_classic_grids() {
        let all = WidgetKind::all();
        use WidgetKind::*;
        assert_eq!(widgets_for(Band::Compact, all), vec![Worktrees, Jobs, Cost]);
        assert_eq!(widgets_for(Band::Medium, all).len(), 6);
        assert_eq!(widgets_for(Band::Wide, all).len(), all.len());
        assert!(widgets_for(Band::TooSmall, all).is_empty());
        assert_eq!(cols_for(Band::Compact, 3), 1);
        assert_eq!(cols_for(Band::Medium, 6), 2);
        assert_eq!(cols_for(Band::Wide, 9), 3);
    }
    #[test]
    fn a_short_selection_gets_wide_stacked_cells() {
        use WidgetKind::*;
        // The user's order is kept, and two tables stack full-width even on a
        // very wide terminal rather than being squeezed side by side.
        let picked = [Jobs, Worktrees];
        assert_eq!(widgets_for(Band::Wide, &picked), vec![Jobs, Worktrees]);
        assert_eq!(cols_for(Band::Wide, 2), 1);
        let placed = place(r(200, 60), &picked, cols_for(Band::Wide, 2));
        assert_eq!(placed[0].1.width, 200);
        assert!(placed[1].1.y > placed[0].1.y);
        assert_eq!(cols_for(Band::Wide, 4), 2);
        assert_eq!(cols_for(Band::Compact, 4), 1);
    }
    #[test]
    fn stacked_tables_get_the_height_their_rows_need() {
        use WidgetKind::*;
        let area = Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 50,
        };
        // Plenty of room: each gets what it asked for, the last takes the spare.
        let p = place_stacked(area, &[Jobs, Worktrees], &[Some(12), Some(10)]);
        assert_eq!((p[0].1.height, p[1].1.height), (12, 38));
        assert_eq!(p[1].1.y, 12);
        // Not enough room: a long table can't starve a short one.
        let p = place_stacked(area, &[Jobs, Worktrees], &[Some(40), Some(14)]);
        assert_eq!((p[0].1.height, p[1].1.height), (36, 14));
        let p = place_stacked(area, &[Jobs, Worktrees], &[Some(40), Some(40)]);
        assert_eq!((p[0].1.height, p[1].1.height), (25, 25));
        // Always exactly fills the area, never overlaps.
        for (a, b) in [(7, 90), (60, 3), (25, 25)] {
            let p = place_stacked(area, &[Jobs, Worktrees], &[Some(a), Some(b)]);
            assert_eq!(p[0].1.height + p[1].1.height, 50, "{a} {b}");
            assert_eq!(p[0].1.y + p[0].1.height, p[1].1.y);
        }
    }

    #[test]
    fn place_covers_area() {
        let a = r(200, 60);
        let kinds = vec![
            WidgetKind::Worktrees,
            WidgetKind::Jobs,
            WidgetKind::Cost,
            WidgetKind::Code,
        ];
        let placed = place(a, &kinds, 2);
        assert_eq!(placed.len(), 4);
        for (_, rc) in &placed {
            assert!(rc.right() <= a.right() && rc.bottom() <= a.bottom());
        }
    }
}

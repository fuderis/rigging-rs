//! Shared scrolling helpers used by the built-in widgets.
//!
//! The helpers are intentionally tiny and stateless: a widget keeps its own `offset`
//! and calls [`apply`] from `handle_key`, then [`window`] + [`with_scrollbar`] from `render_frame`.

use crate::utils::ansi;
use crossterm::{
    event::{KeyCode, KeyEvent},
    style::{Color, Stylize},
};

/// Scroll action decoded from a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAction {
    LineUp,
    LineDown,
    PageUp,
    PageDown,
    Top,
    Bottom,
}

/// Decodes a scroll key.
///
/// `Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End` are always recognised.
/// With `vim_keys` also `k`/`j` and `g`/`G` are accepted.
pub fn action_for(key: &KeyEvent, vim_keys: bool) -> Option<ScrollAction> {
    match key.code {
        KeyCode::Up => Some(ScrollAction::LineUp),
        KeyCode::Down => Some(ScrollAction::LineDown),
        KeyCode::PageUp => Some(ScrollAction::PageUp),
        KeyCode::PageDown => Some(ScrollAction::PageDown),
        KeyCode::Home => Some(ScrollAction::Top),
        KeyCode::End => Some(ScrollAction::Bottom),
        KeyCode::Char('k') if vim_keys => Some(ScrollAction::LineUp),
        KeyCode::Char('j') if vim_keys => Some(ScrollAction::LineDown),
        KeyCode::Char('g') if vim_keys => Some(ScrollAction::Top),
        KeyCode::Char('G') if vim_keys => Some(ScrollAction::Bottom),
        _ => None,
    }
}

/// Maximum valid scroll offset for `total` lines shown through a `view` rows tall window.
#[inline]
pub fn max_offset(total: usize, view: usize) -> usize {
    total.saturating_sub(view)
}

/// Applies `action` to `offset` and returns the new, clamped offset.
pub fn apply(offset: usize, action: ScrollAction, total: usize, view: usize) -> usize {
    let max = max_offset(total, view);
    let page = view.saturating_sub(1).max(1);

    let next = match action {
        ScrollAction::LineUp => offset.saturating_sub(1),
        ScrollAction::LineDown => offset.saturating_add(1),
        ScrollAction::PageUp => offset.saturating_sub(page),
        ScrollAction::PageDown => offset.saturating_add(page),
        ScrollAction::Top => 0,
        ScrollAction::Bottom => max,
    };

    next.min(max)
}

/// Returns the offset that makes the line range `start..end` visible, changing `offset` as little as possible.
///
/// If the range is taller than the window its first line is aligned to the top.
pub fn ensure_visible(offset: usize, start: usize, end: usize, view: usize) -> usize {
    if view == 0 {
        return 0;
    }
    if end.saturating_sub(start) >= view || start < offset {
        start
    } else if end > offset + view {
        end - view
    } else {
        offset
    }
}

/// Returns the visible part of `lines` (`offset..offset + view`).
pub fn window(lines: &[String], offset: usize, view: usize) -> Vec<String> {
    let max = max_offset(lines.len(), view);
    let start = offset.min(max);
    let end = (start + view).min(lines.len());
    lines[start..end].to_vec()
}

/// Appends a one-column scrollbar to every line of an already windowed slice.
///
/// * `width` - total width available **including** the scrollbar column
///   (the lines must have been rendered for `width - 1`). `None` pads to the widest line.
/// * `offset` / `total` - position of the window inside the full content.
/// * `color` - scrollbar color (`None` = dark grey).
pub fn with_scrollbar(
    lines: Vec<String>,
    width: Option<usize>,
    offset: usize,
    total: usize,
    color: Option<Color>,
) -> Vec<String> {
    let color = color.unwrap_or(Color::DarkGrey);
    let rows = lines.len();
    if rows == 0 {
        return lines;
    }

    let target = match width {
        Some(w) => w.saturating_sub(1),
        None => lines.iter().map(|l| ansi::visible_width(l)).max().unwrap_or(0),
    };

    let max = max_offset(total, rows);
    let thumb_len = if total == 0 {
        rows
    } else {
        ((rows * rows) / total).clamp(1, rows)
    };
    let thumb_start = if max == 0 {
        0
    } else {
        (offset.min(max) * (rows - thumb_len)) / max
    };

    lines
        .into_iter()
        .enumerate()
        .map(|(row, line)| {
            let line = if ansi::visible_width(&line) > target {
                ansi::truncate_str(&line, target)
            } else {
                line
            };
            let pad = target.saturating_sub(ansi::visible_width(&line));
            let on_thumb = row >= thumb_start && row < thumb_start + thumb_len;
            let bar = if on_thumb {
                "┃".with(color).to_string()
            } else {
                "│".with(color).dim().to_string()
            };
            format!("{line}\x1b[0m{}{bar}", " ".repeat(pad))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_clamps_to_bounds() {
        assert_eq!(apply(0, ScrollAction::LineUp, 20, 5), 0);
        assert_eq!(apply(0, ScrollAction::LineDown, 20, 5), 1);
        assert_eq!(apply(14, ScrollAction::LineDown, 20, 5), 15);
        assert_eq!(apply(15, ScrollAction::LineDown, 20, 5), 15);
        assert_eq!(apply(0, ScrollAction::PageDown, 20, 5), 4);
        assert_eq!(apply(10, ScrollAction::PageUp, 20, 5), 6);
        assert_eq!(apply(3, ScrollAction::Bottom, 20, 5), 15);
        assert_eq!(apply(9, ScrollAction::Top, 20, 5), 0);
    }

    #[test]
    fn apply_with_content_smaller_than_view() {
        assert_eq!(apply(3, ScrollAction::LineDown, 3, 10), 0);
        assert_eq!(apply(0, ScrollAction::Bottom, 3, 10), 0);
    }

    #[test]
    fn ensure_visible_moves_minimally() {
        // already visible
        assert_eq!(ensure_visible(5, 6, 8, 5), 5);
        // above the window
        assert_eq!(ensure_visible(5, 2, 3, 5), 2);
        // below the window
        assert_eq!(ensure_visible(0, 7, 8, 5), 3);
        // taller than the window: align the top
        assert_eq!(ensure_visible(0, 4, 20, 5), 4);
    }

    #[test]
    fn window_is_clamped() {
        let lines: Vec<String> = (0..10).map(|i| i.to_string()).collect();
        assert_eq!(window(&lines, 0, 3), vec!["0", "1", "2"]);
        assert_eq!(window(&lines, 100, 3), vec!["7", "8", "9"]);
        assert_eq!(window(&lines, 2, 50).len(), 10);
    }

    #[test]
    fn scrollbar_uses_the_given_color() {
        let out = with_scrollbar(vec!["a".to_string()], Some(4), 0, 10, Some(Color::Red));
        assert!(out[0].contains("\x1b[38;5;9m"));
    }

    #[test]
    fn scrollbar_keeps_width_and_marks_thumb() {
        let lines = vec!["ab".to_string(), "c".to_string(), "".to_string()];
        let out = with_scrollbar(lines, Some(6), 0, 30, None);
        assert_eq!(out.len(), 3);
        for l in &out {
            assert_eq!(ansi::visible_width(l), 6);
        }
        assert!(out[0].contains('┃'));
        assert!(out[2].contains('│'));
    }
}

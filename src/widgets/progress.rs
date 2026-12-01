use crate::{
    render::{block::Block, widget::Widget},
    utils::ansi,
};
use std::sync::Arc;

/// Progress status.
#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// Current value.
    pub current: usize,
    /// Total value.
    pub total: usize,
    /// Text label.
    pub label: Option<String>,
}

/// Progress bar widget.
///
/// Always a single row (a too long label is truncated to the terminal width).
/// With [`cancellable`](Block::cancellable) `Esc` aborts it and `render()` returns `None`;
/// a running handler can notice that through `Context::is_cancelled`.
///
/// # Examples
///
/// ```no_run
/// use rigging::widgets::ProgressBar;
///
/// # async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
/// let finished = ProgressBar::new_with_label(0, 100, "Downloading")
///     .cancellable(true)
///     .handler(|mut ctx| async move {
///         for i in 1..=100 {
///             if ctx.is_cancelled() {
///                 return;
///             }
///             ctx.current = i;
///             ctx.notify();
///             tokio::time::sleep(std::time::Duration::from_millis(20)).await;
///         }
///         ctx.finish();
///     })
///     .render()
///     .await?;
///
/// println!("{}", if finished.is_some() { "done" } else { "cancelled" });
/// # Ok(())
/// # }
/// ```
pub struct ProgressBar {
    pub(crate) filled_char: char,
    pub(crate) empty_char: char,
    pub(crate) show_percentage: bool,
}

impl ProgressBar {
    pub fn new(current: usize, total: usize) -> Block<Self> {
        Block::new(
            Self {
                filled_char: '█',
                empty_char: '░',
                show_percentage: true,
            },
            Progress {
                current,
                total,
                label: None,
            },
        )
    }

    pub fn new_with_label(current: usize, total: usize, label: impl Into<String>) -> Block<Self> {
        Block::new(
            Self {
                filled_char: '█',
                empty_char: '░',
                show_percentage: true,
            },
            Progress {
                current,
                total,
                label: Some(label.into()),
            },
        )
    }
}

impl Block<ProgressBar> {
    pub fn filled_char(mut self, ch: char) -> Self {
        self.inner.filled_char = ch;
        self
    }

    pub fn empty_char(mut self, ch: char) -> Self {
        self.inner.empty_char = ch;
        self
    }

    pub fn show_percentage(mut self, show: bool) -> Self {
        self.inner.show_percentage = show;
        self
    }
}

impl Widget for ProgressBar {
    type State = Progress;
    type Output = ();
    type Event = ();

    fn is_changed(&self) -> bool {
        false
    }

    fn is_finished(&self) -> bool {
        true
    }

    fn cancel_on_esc(&self) -> bool {
        // aborted only on request: `Block::cancellable(true)`
        false
    }

    fn render_frame(
        &mut self,
        state: &Arc<Self::State>,
        max_width: Option<usize>,
        _is_final: bool,
    ) -> Vec<String> {
        let width = max_width.unwrap_or(80);

        if width == 0 {
            return vec![String::new()];
        }

        let current = state.current;
        let total = state.total;

        let ratio = if total == 0 {
            1.0
        } else {
            (current as f64 / total as f64).clamp(0.0, 1.0)
        };

        // keep at least a minimal bar next to the label
        let min_bar = 10.min(width);
        let prefix = match &state.label {
            Some(l) if !l.is_empty() => {
                let suffix_w = if self.show_percentage { 5 } else { 0 };
                let room = width.saturating_sub(suffix_w + min_bar + 1);
                format!("{} ", ansi::truncate_str(l, room))
            }
            _ => String::new(),
        };

        let suffix = if self.show_percentage {
            let percent = (ratio * 100.0) as usize;
            format!(" {percent:>3}%")
        } else {
            String::new()
        };

        let prefix_width = ansi::visible_width(&prefix);
        let suffix_width = ansi::visible_width(&suffix);
        let bar_width = width.saturating_sub(prefix_width + suffix_width);

        if bar_width == 0 {
            let line = format!("{prefix}{suffix}");
            return vec![format!("{}\x1b[0m", ansi::truncate_str(&line, width))];
        }

        let filled_len = (bar_width as f64 * ratio).round() as usize;
        let empty_len = bar_width.saturating_sub(filled_len);

        let bar: String = std::iter::repeat(self.filled_char)
            .take(filled_len)
            .chain(std::iter::repeat(self.empty_char).take(empty_len))
            .collect();

        vec![format!("{prefix}{bar}{suffix}\x1b[0m")]
    }

    fn extract_output(&mut self) -> Self::Output {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn render(block: &mut Block<ProgressBar>, width: usize) -> Vec<String> {
        block.render_frame_with_viewport(width, Some(5), false)
    }

    #[test]
    fn renders_one_row_of_exact_width() {
        let mut block = ProgressBar::new_with_label(50, 100, "Working");
        let lines = render(&mut block, 40);
        assert_eq!(lines.len(), 1);
        // Block default padding: 1 column on the right
        assert_eq!(ansi::visible_width(&lines[0]), 39);
        assert!(lines[0].contains("50%"));
    }

    #[test]
    fn long_label_is_truncated_not_overflowing() {
        let mut block = ProgressBar::new_with_label(1, 2, "L".repeat(200));
        let lines = render(&mut block, 30);
        assert_eq!(lines.len(), 1);
        assert!(ansi::visible_width(&lines[0]) <= 29);
    }

    #[test]
    fn zero_total_is_complete_and_overflow_is_clamped() {
        let mut block = ProgressBar::new(0, 0);
        assert!(render(&mut block, 20)[0].contains("100%"));

        let mut block = ProgressBar::new(500, 100);
        assert!(render(&mut block, 20)[0].contains("100%"));
    }

    #[test]
    fn esc_cancels_only_when_the_block_is_cancellable() {
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

        let mut block = ProgressBar::new(0, 10);
        assert!(!block.process_key(esc));
        assert!(!block.is_cancelled());

        let mut block = ProgressBar::new(0, 10).cancellable(true);
        assert!(block.process_key(esc));
        assert!(block.is_cancelled());
    }
}

use crate::{
    render::{block::Block, widget::Widget},
    utils::ansi,
};

use crossterm::{
    event::{KeyCode, KeyEvent, KeyModifiers},
    style::{Attribute, Color, SetAttribute, SetForegroundColor},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(feature = "highlight")]
use crate::theme::CodeTheme;
#[cfg(feature = "markdown")]
use crate::{
    render::markdown::Markdown,
    style::{BulletStyle, StripeStyle},
};

const DIGIT_TIMEOUT: Duration = Duration::from_millis(500);

/// Interactive selection menu.
///
/// Returns `Some(index)` of the chosen item and `None` if the user pressed `Esc`.
///
/// Keys: `↑`/`↓` or `k`/`j` move the selection (wrapping around), `PageUp`/`PageDown` jump by a page,
/// `Home`/`End` go to the first/last item, digits jump to an item by its number,
/// `Enter` / `Ctrl+J` confirm, `Esc` cancels.
///
/// The widget only lays out the prompt and the items. Menus taller than the terminal (or than
/// `max_height`) are scrolled by the `Block`: the prompt stays pinned on top, the item list gets a
/// scrollbar and the selected item is always kept visible.
///
/// # Examples
///
/// ```no_run
/// use rigging::widgets::SelectMenu;
///
/// # async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
/// let items = vec!["Fast", "Balanced", "Small"];
///
/// match SelectMenu::new("Choose a profile:", items.clone()).render().await? {
///     Some(idx) => println!("selected: {}", items[idx]),
///     None => println!("cancelled with Esc"),
/// }
/// # Ok(())
/// # }
/// ```
pub struct SelectMenu {
    prompt: String,
    items: Vec<String>,
    selected_idx: usize,
    selected_color: Color,
    output: Option<usize>,
    is_finished: bool,
    dirty: bool,
    digit_buffer: String,
    last_digit_time: Option<Instant>,

    /// Rows of the prompt in the last frame (pinned by the Block).
    prompt_rows: usize,
    /// First and last row of the selected item in the last frame.
    selected_rows: (usize, usize),
    /// Rows visible at once (reported by the Block), used by `PageUp` / `PageDown`.
    page_items: usize,

    /// Configuration for Markdown parsing and rendering.
    #[cfg(feature = "markdown")]
    pub(crate) markdown: Option<Markdown>,
}

impl SelectMenu {
    pub fn new(prompt: impl Into<String>, items: Vec<impl Into<String>>) -> Block<Self> {
        let items: Vec<String> = items.into_iter().map(Into::into).collect();
        Block::new(
            Self {
                prompt: prompt.into(),
                items,
                selected_idx: 0,
                selected_color: Color::Cyan,
                output: None,
                is_finished: false,
                dirty: true,
                digit_buffer: String::new(),
                last_digit_time: None,

                prompt_rows: 0,
                selected_rows: (0, 0),
                page_items: 1,

                #[cfg(feature = "markdown")]
                markdown: Some(Markdown::default()),
            },
            (),
        )
    }

    /// Renders a piece of text (prompt or item) into wrapped lines.
    fn render_text(&self, text: &str, width: Option<usize>, trim_start: bool) -> Vec<String> {
        #[cfg(feature = "markdown")]
        {
            if let Some(md) = &self.markdown {
                let rendered = md.render(text, width.map_or(usize::MAX, |w| w.max(1)));
                let mut trimmed = rendered.trim_end_matches(|c| c == '\r' || c == '\n');
                if trim_start {
                    trimmed = trimmed.trim_start_matches(|c| c == '\r' || c == '\n');
                }
                return trimmed.lines().map(str::to_owned).collect();
            }
        }

        let _ = trim_start;
        match width {
            Some(w) if w > 0 => ansi::wrap_terminal_text(text, w),
            _ => text.lines().map(str::to_owned).collect(),
        }
    }

    /// Builds all item rows for the given width.
    ///
    /// Returns the rows plus the `start..end` row range of every item.
    fn build_items(&self, width: Option<usize>) -> (Vec<String>, Vec<(usize, usize)>) {
        let digits = self.items.len().to_string().len();
        let prefix_w = digits + 2; // "N. "
        let item_w = width.map(|w| w.saturating_sub(prefix_w).max(1));

        let highlight = format!(
            "{}{}",
            SetForegroundColor(self.selected_color),
            SetAttribute(Attribute::Bold)
        );

        let mut lines = Vec::new();
        let mut ranges = Vec::with_capacity(self.items.len());

        for (idx, item) in self.items.iter().enumerate() {
            let mut rendered = self.render_text(item, item_w, true);
            if rendered.is_empty() {
                rendered.push(item.clone());
            }

            let start = lines.len();
            for (line_idx, item_line) in rendered.into_iter().enumerate() {
                let prefix = if line_idx == 0 {
                    format!("{:>digits$}. ", idx + 1)
                } else {
                    " ".repeat(prefix_w)
                };
                let raw = format!("{prefix}{item_line}");

                if idx == self.selected_idx {
                    // inline resets (markdown) would drop the highlight: restore it after each of them
                    let body = raw.replace("\x1b[0m", &format!("\x1b[0m{highlight}"));
                    lines.push(format!("{highlight}{body}\x1b[0m"));
                } else {
                    lines.push(format!("{raw}\x1b[0m"));
                }
            }
            ranges.push((start, lines.len()));
        }

        (lines, ranges)
    }

    fn handle_digit_input(&mut self, digit: char) -> bool {
        let now = Instant::now();
        let len = self.items.len();

        let expired = self
            .last_digit_time
            .map_or(true, |last| now.duration_since(last) > DIGIT_TIMEOUT);
        if expired {
            self.digit_buffer.clear();
        }
        self.last_digit_time = Some(now);
        self.digit_buffer.push(digit);

        let valid = move |n: &usize| *n >= 1 && *n <= len;
        let mut target = self.digit_buffer.parse::<usize>().ok().filter(valid);

        if target.is_none() {
            // not a valid multi-digit number (e.g. "13" for 12 items): start over from this digit
            self.digit_buffer.clear();
            self.digit_buffer.push(digit);
            target = self.digit_buffer.parse::<usize>().ok().filter(valid);
        }

        match target {
            Some(num) if self.selected_idx != num - 1 => {
                self.selected_idx = num - 1;
                true
            }
            _ => false,
        }
    }

    fn finish_with_selection(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.output = Some(self.selected_idx);
        self.is_finished = true;
        self.dirty = true;
    }
}

impl Block<SelectMenu> {
    pub fn select_color(mut self, color: Color) -> Self {
        self.inner.selected_color = color;
        self
    }

    #[cfg(feature = "markdown")]
    pub fn markdown(mut self, enable: bool) -> Self {
        if enable && self.inner.markdown.is_none() {
            self.inner.markdown = Some(Markdown::default());
        } else if !enable {
            self.inner.markdown = None;
        }
        self
    }

    #[cfg(feature = "markdown")]
    pub fn accent_color(mut self, color: Color) -> Self {
        if let Some(md) = self.inner.markdown.take() {
            self.inner.markdown =
                Some(md.stripe_color(color).bullet_color(color).code_color(color));
        }
        self.inner.selected_color = color;
        self
    }

    #[cfg(feature = "markdown")]
    pub fn stripe_style(mut self, style: StripeStyle) -> Self {
        let md = self.inner.markdown.take().unwrap_or_default();
        self.inner.markdown = Some(md.stripe_style(style));
        self
    }

    #[cfg(feature = "markdown")]
    pub fn stripe_color(mut self, color: Color) -> Self {
        let md = self.inner.markdown.take().unwrap_or_default();
        self.inner.markdown = Some(md.stripe_color(color));
        self
    }

    #[cfg(feature = "markdown")]
    pub fn bullet_style(mut self, style: BulletStyle) -> Self {
        let md = self.inner.markdown.take().unwrap_or_default();
        self.inner.markdown = Some(md.bullet_style(style));
        self
    }

    #[cfg(feature = "markdown")]
    pub fn bullet_color(mut self, color: Color) -> Self {
        let md = self.inner.markdown.take().unwrap_or_default();
        self.inner.markdown = Some(md.bullet_color(color));
        self
    }

    #[cfg(feature = "markdown")]
    pub fn code_color(mut self, color: Color) -> Self {
        let md = self.inner.markdown.take().unwrap_or_default();
        self.inner.markdown = Some(md.code_color(color));
        self
    }

    #[cfg(all(feature = "markdown", feature = "highlight"))]
    pub fn code_theme(mut self, theme: CodeTheme) -> Self {
        let md = self.inner.markdown.take().unwrap_or_default();
        self.inner.markdown = Some(md.theme(theme));
        self
    }
}

impl Widget for SelectMenu {
    type State = ();
    type Output = usize;
    type Event = ();

    fn is_changed(&self) -> bool {
        self.dirty
    }

    fn is_finished(&self) -> bool {
        self.is_finished
    }

    fn render_frame(
        &mut self,
        _state: &Arc<Self::State>,
        max_width: Option<usize>,
        _is_final: bool,
    ) -> Vec<String> {
        self.dirty = false;

        let mut lines = self.render_text(&self.prompt, max_width, false);
        let (item_lines, ranges) = self.build_items(max_width);

        self.prompt_rows = lines.len();
        let (start, end) = ranges.get(self.selected_idx).copied().unwrap_or((0, 0));
        self.selected_rows = (self.prompt_rows + start, self.prompt_rows + end);

        lines.extend(item_lines);
        lines
    }

    fn pinned_rows(&self) -> (usize, usize) {
        (self.prompt_rows, 0)
    }

    fn focus_rows(&self) -> Option<(usize, usize)> {
        Some(self.selected_rows)
    }

    fn uses_navigation_keys(&self) -> bool {
        true
    }

    fn on_viewport(&mut self, view_rows: usize) {
        self.page_items = view_rows.max(1);
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if self.is_finished {
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('j') {
            self.finish_with_selection();
            return;
        }

        // nothing to choose from: only `Esc` (handled by the Block) leaves the menu
        if self.items.is_empty() {
            return;
        }

        let last = self.items.len() - 1;
        let mut moved = false;

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.digit_buffer.clear();
                self.selected_idx = if self.selected_idx > 0 {
                    self.selected_idx - 1
                } else {
                    last
                };
                moved = true;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.digit_buffer.clear();
                self.selected_idx = if self.selected_idx < last {
                    self.selected_idx + 1
                } else {
                    0
                };
                moved = true;
            }
            KeyCode::PageUp => {
                self.digit_buffer.clear();
                let target = self.selected_idx.saturating_sub(self.page_items.max(1));
                moved = target != self.selected_idx;
                self.selected_idx = target;
            }
            KeyCode::PageDown => {
                self.digit_buffer.clear();
                let target = (self.selected_idx + self.page_items.max(1)).min(last);
                moved = target != self.selected_idx;
                self.selected_idx = target;
            }
            KeyCode::Home => {
                self.digit_buffer.clear();
                moved = self.selected_idx != 0;
                self.selected_idx = 0;
            }
            KeyCode::End => {
                self.digit_buffer.clear();
                moved = self.selected_idx != last;
                self.selected_idx = last;
            }
            KeyCode::Char(ch @ '0'..='9') => {
                moved = self.handle_digit_input(ch);
            }
            KeyCode::Enter => {
                self.finish_with_selection();
                return;
            }
            _ => {}
        }

        if moved {
            self.dirty = true;
        }
    }

    fn extract_output(&mut self) -> Self::Output {
        self.output.take().unwrap_or(self.selected_idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn items(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("item-{i}")).collect()
    }

    fn frame(block: &mut Block<SelectMenu>, w: usize, rows: Option<usize>) -> Vec<String> {
        block.render_frame_with_viewport(w, rows, false)
    }

    fn strip(s: &str) -> String {
        strip_ansi_escapes::strip_str(s)
    }

    fn visible_text(lines: &[String]) -> String {
        lines.iter().map(|l| strip(l)).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn enter_returns_selected_index() {
        let mut block = SelectMenu::new("Pick", items(3));
        block.process_key(key(KeyCode::Down));
        block.process_key(key(KeyCode::Down));
        block.process_key(key(KeyCode::Enter));

        assert!(block.inner.is_finished());
        assert_eq!(block.inner.extract_output(), 2);
    }

    #[test]
    fn esc_cancels_in_the_block_even_for_empty_menu() {
        let mut block = SelectMenu::new("Pick", items(3));
        assert!(block.process_key(key(KeyCode::Esc)));
        assert!(block.is_cancelled());

        let mut block = SelectMenu::new("Pick", Vec::<String>::new());
        block.process_key(key(KeyCode::Esc));
        assert!(block.is_cancelled());
    }

    #[test]
    fn selection_wraps_around() {
        let mut block = SelectMenu::new("Pick", items(3));
        block.process_key(key(KeyCode::Up));
        block.process_key(key(KeyCode::Enter));
        assert_eq!(block.inner.extract_output(), 2);

        let mut block = SelectMenu::new("Pick", items(3));
        block.process_key(key(KeyCode::End));
        block.process_key(key(KeyCode::Down));
        block.process_key(key(KeyCode::Enter));
        assert_eq!(block.inner.extract_output(), 0);
    }

    #[test]
    fn digits_jump_to_item_and_reject_out_of_range() {
        let mut block = SelectMenu::new("Pick", items(5));
        block.process_key(key(KeyCode::Char('4')));
        block.process_key(key(KeyCode::Enter));
        assert_eq!(block.inner.extract_output(), 3);

        let mut block = SelectMenu::new("Pick", items(5));
        block.process_key(key(KeyCode::Char('9')));
        block.process_key(key(KeyCode::Enter));
        assert_eq!(block.inner.extract_output(), 0);
    }

    #[test]
    fn fits_without_scrolling() {
        let mut block = SelectMenu::new("Pick", items(3));
        let lines = frame(&mut block, 40, Some(20));
        assert_eq!(lines.len(), 4);
        assert!(!visible_text(&lines).contains('┃'));
    }

    #[test]
    fn long_menu_is_windowed_by_the_block() {
        let mut block = SelectMenu::new("Pick", items(100));
        let lines = frame(&mut block, 40, Some(10));

        assert_eq!(lines.len(), 10);
        assert!(visible_text(&lines).starts_with("Pick"), "prompt stays pinned");
        assert!(visible_text(&lines).contains("item-1"));
        assert!(!visible_text(&lines).contains("item-50"));
        assert!(visible_text(&lines).contains('┃'), "scrollbar expected");
    }

    #[test]
    fn selected_item_stays_visible_while_moving() {
        let mut block = SelectMenu::new("Pick", items(100));
        let _ = frame(&mut block, 40, Some(10));

        for _ in 0..30 {
            block.process_key(key(KeyCode::Down));
            let lines = frame(&mut block, 40, Some(10));
            assert_eq!(lines.len(), 10);
            assert!(visible_text(&lines).starts_with("Pick"));

            let selected = block.inner.selected_idx + 1;
            assert!(
                visible_text(&lines).contains(&format!("item-{selected}")),
                "item-{selected} is not visible"
            );
        }
    }

    #[test]
    fn wrapping_to_the_last_item_scrolls_to_the_end() {
        let mut block = SelectMenu::new("Pick", items(100));
        let _ = frame(&mut block, 40, Some(10));

        block.process_key(key(KeyCode::Up)); // wraps to item 100
        let lines = frame(&mut block, 40, Some(10));
        assert_eq!(lines.len(), 10);
        assert!(visible_text(&lines).contains("item-100"));
    }

    #[test]
    fn page_keys_move_the_selection_by_a_page() {
        let mut block = SelectMenu::new("Pick", items(100));
        let _ = frame(&mut block, 40, Some(10));

        block.process_key(key(KeyCode::PageDown));
        assert_eq!(block.inner.selected_idx, 9);

        block.process_key(key(KeyCode::End));
        assert_eq!(block.inner.selected_idx, 99);

        block.process_key(key(KeyCode::Home));
        assert_eq!(block.inner.selected_idx, 0);
    }

    #[test]
    fn tiny_windows_never_overflow() {
        for rows in 1..=6 {
            let mut block =
                SelectMenu::new("A long prompt\n\nwith several\n\nparagraphs", items(20));
            let lines = frame(&mut block, 30, Some(rows));
            assert!(lines.len() <= rows, "rows {rows}: got {}", lines.len());
        }
    }

    #[test]
    fn long_prompt_is_shortened_but_items_stay_reachable() {
        let prompt = (1..=40)
            .map(|i| format!("p{i}"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut block = SelectMenu::new(prompt, items(10));
        let lines = frame(&mut block, 40, Some(12));

        assert_eq!(lines.len(), 12);
        assert!(visible_text(&lines).contains("item-1"));
    }

    #[test]
    fn multiline_items_are_wrapped_and_never_too_wide() {
        let long = "word ".repeat(40);
        let mut block = SelectMenu::new("Pick", vec![long, "short".to_string()]);
        for l in &frame(&mut block, 30, Some(30)) {
            assert!(crate::utils::ansi::visible_width(l) <= 29, "too wide: {l:?}");
        }
    }

    #[test]
    fn final_render_shows_every_item() {
        let mut block = SelectMenu::new("Pick", items(100));
        let lines = block.render_frame_with_viewport(40, None, true);
        assert!(lines.len() >= 101);
    }
}

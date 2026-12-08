use crate::{
    render::{block::Block, widget::Widget},
    utils::ansi,
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{
    fmt::Display,
    sync::Arc,
    sync::atomic::{AtomicUsize, Ordering},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use std::{collections::HashMap, sync::LazyLock};
use tokio::sync::Mutex;

/// Global storage for command histories separated by buffer ID (`u64`).
static COMMAND_HISTORIES: LazyLock<Mutex<HashMap<u64, Vec<Arc<String>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A text input widget supporting single-line and multi-line modes, secret masking,
/// scrolling, and command history buffers.
///
/// Returns `Some(text)` on submit (`Enter`, or `Alt+Enter` / `Ctrl+J` in multi-line mode;
/// the default value is returned for an empty input) and `None` if the user pressed `Esc`
/// (cancellation is handled by the `Block`).
///
/// Long lines scroll horizontally inside the widget; multi-line inputs taller than the terminal are
/// scrolled vertically by the `Block` (scrollbar included), which keeps the cursor row visible.
/// The final frame prints the whole text.
///
/// # Examples
///
/// ```no_run
/// use rigging::widgets::Input;
///
/// # async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
/// let name = Input::new()
///     .placeholder("your name")
///     .default_val("anonymous")
///     .show_cursor(true)
///     .render()
///     .await?;
///
/// match name {
///     Some(name) => println!("hello, {name}"),
///     None => println!("cancelled with Esc"),
/// }
/// # Ok(())
/// # }
/// ```
pub struct Input {
    /// Default fallback value returned if the input is empty on submit.
    default: Option<String>,
    /// Placeholder text rendered when the input buffer is empty.
    placeholder: Option<String>,
    /// Indicates whether character masking (asterisks) is active.
    secret: bool,
    /// Indicates whether multi-line editing is enabled.
    multiline: bool,

    /// Text lines contained in the input field.
    pub(crate) lines: Vec<String>,
    /// Active line index of the cursor.
    pub(crate) cursor_line: usize,
    /// Active column position (in character count) of the cursor.
    pub(crate) cursor_col: usize,

    /// Horizontal scrolling offset (in characters).
    pub(crate) h_scroll: AtomicUsize,

    /// Indicates whether the input interaction has ended.
    finished: bool,
    /// Tracks if the widget state changed and requires re-rendering.
    is_changed: bool,

    /// ID of the history buffer being used (`None` disables history).
    buffer_id: Option<u64>,
    /// Maximum limit of saved commands in history.
    buffer_limit: Option<usize>,
    /// Current index within the navigated command history.
    history_idx: Option<usize>,
    /// Draft of user input stored before navigating through history.
    saved_draft: String,
}

impl Input {
    /// Creates a new `Input` widget wrapped inside a [`Block`] with internal [`String`] state.
    pub fn new() -> Block<Self> {
        let input = Self {
            default: None,
            placeholder: None,
            secret: false,
            multiline: false,
            lines: vec![String::new()],
            cursor_line: 0,
            cursor_col: 0,
            h_scroll: AtomicUsize::new(0),
            finished: false,
            is_changed: true,
            buffer_id: None,
            buffer_limit: None,
            history_idx: None,
            saved_draft: String::new(),
        };

        Block::new(input, ())
    }

    /// Clears the history buffer associated with the specified `id`.
    pub async fn remove_buffer(id: u64) {
        let mut histories = COMMAND_HISTORIES.lock().await;
        histories.remove(&id);
    }

    /// Saves current input to history if `buffer_id` is specified and text is non-empty.
    fn save_to_history(&self) {
        let buffer_id = match self.buffer_id {
            Some(id) => id,
            None => return,
        };

        let full_text = self.lines.join("\n");
        let trimmed = full_text.trim().to_string();

        if !trimmed.is_empty() {
            let limit = self.buffer_limit;
            tokio::spawn(async move {
                let mut histories = COMMAND_HISTORIES.lock().await;
                let history = histories.entry(buffer_id).or_default();

                // avoid consecutive duplicate entries
                if history.last().map_or(true, |last| last.as_str() != trimmed) {
                    history.push(Arc::new(trimmed));

                    // enforce capacity limits on history buffer
                    if let Some(limit) = limit {
                        if limit > 0 && history.len() > limit {
                            let drain_count = history.len() - limit;
                            history.drain(0..drain_count);
                        }
                    }
                }
            });
        }
    }

    /// Returns the relative visual X position of the cursor accounting for horizontal scroll and double-width characters.
    pub fn cursor_rel_x(&self) -> usize {
        let h_scroll = self.h_scroll.load(Ordering::Relaxed);
        if self.cursor_col <= h_scroll {
            return 0;
        }

        let current_line = &self.lines[self.cursor_line];
        let visible_chars: String = current_line
            .chars()
            .skip(h_scroll)
            .take(self.cursor_col - h_scroll)
            .collect();

        UnicodeWidthStr::width(visible_chars.as_str())
    }

    /// Returns the row of the cursor within the whole text.
    ///
    /// Vertical scrolling is done by the `Block`, which keeps this row visible.
    pub fn cursor_rel_y(&self) -> usize {
        self.cursor_line
    }

    /// Adjusts the horizontal scroll offset so that the cursor stays inside the field.
    ///
    /// `visible_width` is measured in terminal cells, so wide (CJK / emoji) characters scroll correctly.
    /// Vertical scrolling is not the widget's business: the `Block` does it.
    fn adjust_scroll(&self, visible_width: usize) {
        let chars: Vec<char> = self.lines[self.cursor_line].chars().collect();
        let widths: Vec<usize> = chars
            .iter()
            .map(|c| UnicodeWidthChar::width(*c).unwrap_or(0))
            .collect();

        let cursor = self.cursor_col.min(chars.len());
        let mut h_scroll = self.h_scroll.load(Ordering::Relaxed).min(chars.len());

        if visible_width == 0 || visible_width == usize::MAX {
            h_scroll = 0;
        } else {
            let span = |from: usize, to: usize| -> usize { widths[from..to].iter().sum() };
            // the cursor occupies at least one cell (the width of the char under it, or a blank at the end)
            let cursor_cell = widths.get(cursor).copied().unwrap_or(1).max(1);

            if cursor < h_scroll {
                h_scroll = cursor;
            }

            // scroll right until the cursor cell fits
            while h_scroll < cursor && span(h_scroll, cursor) + cursor_cell > visible_width {
                h_scroll += 1;
            }

            // scroll back left while the free space at the right edge allows it
            while h_scroll > 0 && span(h_scroll - 1, chars.len()) + 1 <= visible_width {
                h_scroll -= 1;
            }
        }

        self.h_scroll.store(h_scroll, Ordering::Relaxed);
    }

    /// Renders the whole input (no scrolling, long lines are wrapped) for the final frame.
    fn render_full(&self, max_width: Option<usize>) -> Vec<String> {
        let is_entirely_empty = self.lines.len() == 1 && self.lines[0].is_empty();

        let source: Vec<String> = if is_entirely_empty {
            vec![self.placeholder.clone().unwrap_or_default()]
        } else if self.secret {
            self.lines
                .iter()
                .map(|l| "*".repeat(char_count(l)))
                .collect()
        } else {
            self.lines.clone()
        };

        let mut out = Vec::with_capacity(source.len());
        for line in source {
            let wrapped = match max_width {
                Some(w) if w > 0 => ansi::wrap_terminal_text(&line, w),
                _ => vec![line],
            };

            if wrapped.is_empty() {
                out.push(String::new());
            } else {
                out.extend(wrapped);
            }
        }
        out
    }
}

impl Widget for Input {
    type State = ();
    type Output = String;
    type Event = ();

    fn is_finished(&self) -> bool {
        self.finished
    }

    fn uses_navigation_keys(&self) -> bool {
        // arrows / Home / End move the cursor; the Block scrolls to the cursor row
        true
    }

    fn is_changed(&self) -> bool {
        self.is_changed
    }

    fn on_resize(&mut self, _cols: u16, _rows: u16) {
        self.is_changed = true;
    }

    fn extract_output(&mut self) -> Self::Output {
        let res = self.lines.join("\n").trim().to_string();
        if res.is_empty() {
            self.default.clone().unwrap_or_default()
        } else {
            res
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        let KeyEvent {
            code, modifiers, ..
        } = key;

        let is_ctrl = modifiers.contains(KeyModifiers::CONTROL);
        let is_alt = modifiers.contains(KeyModifiers::ALT);

        let is_ctrl_j = is_ctrl && code == KeyCode::Char('j');
        let is_raw_enter = code == KeyCode::Enter;

        let should_submit = if self.multiline {
            (is_alt && is_raw_enter) || is_ctrl_j
        } else {
            is_raw_enter || is_ctrl_j
        };

        if should_submit {
            self.save_to_history();
            self.finished = true;
            self.is_changed = true;
            return;
        }

        let is_alt_combo = |target_char: char, require_shift: bool| -> bool {
            if !is_alt {
                return false;
            }
            let has_shift = modifiers.contains(KeyModifiers::SHIFT);
            if require_shift != has_shift {
                return false;
            }
            match code {
                KeyCode::Char(ch) => ch.to_ascii_lowercase() == target_char,
                _ => false,
            }
        };

        let is_home = code == KeyCode::Home
            || (is_ctrl && code == KeyCode::Char('a'))
            || is_alt_combo('h', true);

        let is_end = code == KeyCode::End
            || (is_ctrl && code == KeyCode::Char('e'))
            || is_alt_combo('l', true);

        let is_top = is_alt_combo('k', true);
        let is_bottom = is_alt_combo('j', true);

        let is_left = code == KeyCode::Left
            || (is_ctrl && code == KeyCode::Char('b'))
            || is_alt_combo('h', false);

        let is_right = code == KeyCode::Right
            || (is_ctrl && code == KeyCode::Char('f'))
            || is_alt_combo('l', false);

        let is_up = code == KeyCode::Up
            || (is_ctrl && code == KeyCode::Char('p'))
            || is_alt_combo('k', false);

        let is_down = code == KeyCode::Down
            || (is_ctrl && code == KeyCode::Char('n'))
            || is_alt_combo('j', false);

        let is_backspace = code == KeyCode::Backspace || (is_ctrl && code == KeyCode::Char('h'));
        let is_delete = code == KeyCode::Delete || (is_ctrl && code == KeyCode::Char('d'));
        let is_delete_word = is_ctrl && code == KeyCode::Char('w');

        self.is_changed = true;

        // --- process history navigation ---
        if let Some(buffer_id) = self.buffer_id {
            if is_up || is_down {
                let can_navigate = if self.multiline {
                    (is_up && self.cursor_line == 0)
                        || (is_down && self.cursor_line == self.lines.len().saturating_sub(1))
                } else {
                    true
                };

                if can_navigate {
                    if let Ok(histories) = COMMAND_HISTORIES.try_lock() {
                        if let Some(history) = histories.get(&buffer_id) {
                            if !history.is_empty() {
                                if is_up {
                                    match self.history_idx {
                                        None => {
                                            self.saved_draft = self.lines.join("\n");
                                            let new_idx = history.len() - 1;
                                            self.history_idx = Some(new_idx);
                                            self.lines = vec![history[new_idx].to_string()];
                                        }
                                        Some(idx) if idx > 0 => {
                                            let new_idx = idx - 1;
                                            self.history_idx = Some(new_idx);
                                            self.lines = vec![history[new_idx].to_string()];
                                        }
                                        _ => {}
                                    }
                                } else if is_down {
                                    if let Some(idx) = self.history_idx {
                                        if idx + 1 < history.len() {
                                            let new_idx = idx + 1;
                                            self.history_idx = Some(new_idx);
                                            self.lines = vec![history[new_idx].to_string()];
                                        } else {
                                            self.history_idx = None;
                                            self.lines = self
                                                .saved_draft
                                                .split('\n')
                                                .map(String::from)
                                                .collect();
                                        }
                                    }
                                }

                                self.cursor_line = self.lines.len() - 1;
                                self.cursor_col = char_count(&self.lines[self.cursor_line]);
                                return;
                            }
                        }
                    }
                }
            }
        }

        // manual editing resets history navigation mode
        if is_backspace
            || is_delete
            || is_delete_word
            || matches!(code, KeyCode::Char(_) | KeyCode::Tab)
        {
            self.history_idx = None;
        }

        if is_top {
            if self.multiline {
                self.cursor_line = 0;
                self.cursor_col = self
                    .cursor_col
                    .min(char_count(&self.lines[self.cursor_line]));
            }
        } else if is_bottom {
            if self.multiline && !self.lines.is_empty() {
                self.cursor_line = self.lines.len() - 1;
                self.cursor_col = self
                    .cursor_col
                    .min(char_count(&self.lines[self.cursor_line]));
            }
        } else if is_home {
            self.cursor_col = 0;
        } else if is_end {
            self.cursor_col = char_count(&self.lines[self.cursor_line]);
        } else if is_left {
            if self.cursor_col > 0 {
                self.cursor_col -= 1;
            } else if self.multiline && self.cursor_line > 0 {
                self.cursor_line -= 1;
                self.cursor_col = char_count(&self.lines[self.cursor_line]);
            }
        } else if is_right {
            let len = char_count(&self.lines[self.cursor_line]);
            if self.cursor_col < len {
                self.cursor_col += 1;
            } else if self.multiline && self.cursor_line + 1 < self.lines.len() {
                self.cursor_line += 1;
                self.cursor_col = 0;
            }
        } else if is_up {
            if self.multiline && self.cursor_line > 0 {
                self.cursor_line -= 1;
                self.cursor_col = self
                    .cursor_col
                    .min(char_count(&self.lines[self.cursor_line]));
            }
        } else if is_down {
            if self.multiline && self.cursor_line + 1 < self.lines.len() {
                self.cursor_line += 1;
                self.cursor_col = self
                    .cursor_col
                    .min(char_count(&self.lines[self.cursor_line]));
            }
        } else if is_backspace {
            if self.cursor_col > 0 {
                let idx = char_to_byte_idx(&self.lines[self.cursor_line], self.cursor_col - 1);
                self.lines[self.cursor_line].remove(idx);
                self.cursor_col -= 1;
            } else if self.multiline && self.cursor_line > 0 {
                let current_line = self.lines.remove(self.cursor_line);
                self.cursor_line -= 1;
                let prev_len = char_count(&self.lines[self.cursor_line]);
                self.lines[self.cursor_line].push_str(&current_line);
                self.cursor_col = prev_len;
            }
        } else if is_delete {
            let len = char_count(&self.lines[self.cursor_line]);
            if self.cursor_col < len {
                let idx = char_to_byte_idx(&self.lines[self.cursor_line], self.cursor_col);
                self.lines[self.cursor_line].remove(idx);
            } else if self.multiline && self.cursor_line + 1 < self.lines.len() {
                let next_line = self.lines.remove(self.cursor_line + 1);
                self.lines[self.cursor_line].push_str(&next_line);
            }
        } else if is_delete_word {
            if self.cursor_col > 0 {
                let line = &self.lines[self.cursor_line];
                let chars: Vec<char> = line.chars().collect();
                let target_col = self.cursor_col.min(chars.len());

                let mut new_col = target_col;
                // skip spaces to the left of the cursor
                while new_col > 0 && chars[new_col - 1].is_whitespace() {
                    new_col -= 1;
                }
                // skip word block itself
                while new_col > 0 && !chars[new_col - 1].is_whitespace() {
                    new_col -= 1;
                }

                let start_byte = char_to_byte_idx(line, new_col);
                let end_byte = char_to_byte_idx(line, target_col);

                self.lines[self.cursor_line].drain(start_byte..end_byte);
                self.cursor_col = new_col;
            }
        } else {
            match code {
                KeyCode::Enter if self.multiline => {
                    let byte_idx = char_to_byte_idx(&self.lines[self.cursor_line], self.cursor_col);
                    let right_part = self.lines[self.cursor_line][byte_idx..].to_string();
                    self.lines[self.cursor_line].truncate(byte_idx);
                    self.lines.insert(self.cursor_line + 1, right_part);
                    self.cursor_line += 1;
                    self.cursor_col = 0;
                }
                KeyCode::Tab if !is_ctrl && !is_alt => {
                    // a real tab would break the cursor math: insert spaces instead
                    let byte_idx = char_to_byte_idx(&self.lines[self.cursor_line], self.cursor_col);
                    self.lines[self.cursor_line].insert_str(byte_idx, "    ");
                    self.cursor_col += 4;
                }
                KeyCode::Char(c) if !is_ctrl && !is_alt => {
                    let byte_idx = char_to_byte_idx(&self.lines[self.cursor_line], self.cursor_col);
                    self.lines[self.cursor_line].insert(byte_idx, c);
                    self.cursor_col += 1;
                }
                _ => {}
            }
        }
    }

    fn render_frame(
        &mut self,
        _state: &Arc<()>,
        max_width: Option<usize>,
        is_final: bool,
    ) -> Vec<String> {
        self.is_changed = false;

        if is_final {
            return self.render_full(max_width);
        }

        // all rows are rendered: the Block scrolls them vertically and keeps the cursor row visible
        let text_width = max_width.unwrap_or(usize::MAX);
        self.adjust_scroll(text_width);

        let h_scroll = self.h_scroll.load(Ordering::Relaxed);
        let is_entirely_empty = self.lines.len() == 1 && self.lines[0].is_empty();

        let mut result = Vec::with_capacity(self.lines.len());

        for (line_idx, line) in self.lines.iter().enumerate() {
            if is_entirely_empty && line_idx == 0 {
                // the placeholder is usually styled: clip it ANSI-aware (an empty input never scrolls)
                let placeholder = self.placeholder.as_deref().unwrap_or("");
                result.push(ansi::truncate_str(placeholder, text_width));
            } else if self.secret {
                let stars = "*".repeat(char_count(line));
                let char_start = h_scroll.min(stars.len());
                result.push(clip_to_width(&stars[char_start..], text_width));
            } else {
                let char_start = h_scroll.min(char_count(line));
                let byte_start = char_to_byte_idx(line, char_start);
                result.push(clip_to_width(&line[byte_start..], text_width));
            }
        }

        result
    }

    fn cursor_position(&self) -> Option<(usize, usize)> {
        Some((self.cursor_rel_x(), self.cursor_rel_y()))
    }
}

impl Block<Input> {
    /// Sets the default fallback value returned when the input field is left empty upon submission.
    pub fn default_val(mut self, val: impl Display) -> Self {
        self.inner.default = Some(val.to_string());
        self
    }

    /// Sets the initial text value in the input field (useful for editing existing values).
    pub fn value(mut self, text: impl Display) -> Self {
        let normalized = text.to_string().replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<String> = normalized.split('\n').map(String::from).collect();

        let last_line_idx = lines.len().saturating_sub(1);
        let last_col = char_count(&lines[last_line_idx]);

        self.inner.lines = lines;
        self.inner.cursor_line = last_line_idx;
        self.inner.cursor_col = last_col;
        self.inner.h_scroll.store(0, Ordering::Relaxed);
        self.inner.history_idx = None;
        self.inner.saved_draft.clear();
        self.inner.is_changed = true;
        self
    }

    /// Sets the placeholder text displayed when the input field is empty.
    pub fn placeholder(mut self, text: impl Display) -> Self {
        self.inner.placeholder = Some(text.to_string());
        self
    }

    /// Enables or disables secret masking mode (replaces characters with asterisks).
    pub fn secret(mut self, enabled: bool) -> Self {
        self.inner.secret = enabled;
        self
    }

    /// Enables or disables multi-line input mode.
    pub fn multiline(mut self, enabled: bool) -> Self {
        self.inner.multiline = enabled;
        self
    }

    /// Enables history buffer for the input using the provided `id` and optional entry limit.
    pub fn use_buffer(mut self, id: u64, limit: Option<usize>) -> Self {
        self.inner.buffer_id = Some(id);
        self.inner.buffer_limit = limit;
        self
    }
}

/// Clips a string slice to fit within a specified display width using unicode character widths.
fn clip_to_width(slice: &str, max_width: usize) -> String {
    let mut current_width = 0;
    let mut end_byte = 0;

    for (idx, ch) in slice.char_indices() {
        let ch_width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if current_width + ch_width > max_width {
            break;
        }
        current_width += ch_width;
        end_byte = idx + ch.len_utf8();
    }

    slice[..end_byte].to_string()
}

/// Returns the total character count (Unicode scalar values) of a string slice.
#[inline]
fn char_count(s: &str) -> usize {
    s.chars().count()
}

/// Converts a character index to its corresponding byte index within a string slice.
#[inline]
fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(idx, _)| idx)
        .unwrap_or(s.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_str(block: &mut Block<Input>, text: &str) {
        for ch in text.chars() {
            block.process_key(key(KeyCode::Char(ch)));
        }
    }

    fn frame(block: &mut Block<Input>, w: usize, rows: Option<usize>) -> Vec<String> {
        block.render_frame_with_viewport(w, rows, false)
    }

    #[test]
    fn enter_submits_trimmed_text() {
        let mut block = Input::new();
        type_str(&mut block, "  hello ");
        block.process_key(key(KeyCode::Enter));

        assert!(block.inner.is_finished());
        assert_eq!(block.inner.extract_output(), "hello");
    }

    #[test]
    fn empty_submit_returns_default_or_empty_string() {
        let mut block = Input::new().default_val("fallback");
        block.process_key(key(KeyCode::Enter));
        assert_eq!(block.inner.extract_output(), "fallback");

        let mut block = Input::new();
        block.process_key(key(KeyCode::Enter));
        assert_eq!(block.inner.extract_output(), "");
    }

    #[test]
    fn esc_is_handled_by_the_block_even_with_text() {
        let mut block = Input::new().default_val("fallback");
        type_str(&mut block, "abc");
        assert!(block.process_key(key(KeyCode::Esc)));

        assert!(block.is_cancelled());
        assert!(!block.inner.is_finished(), "the widget never sees Esc");
    }

    #[test]
    fn multiline_enter_inserts_newline_and_alt_enter_submits() {
        let mut block = Input::new().multiline(true);
        type_str(&mut block, "a");
        block.process_key(key(KeyCode::Enter));
        type_str(&mut block, "b");
        assert!(!block.inner.is_finished());

        block.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
        assert_eq!(block.inner.extract_output(), "a\nb");
    }

    #[test]
    fn tab_inserts_spaces() {
        let mut block = Input::new();
        block.process_key(key(KeyCode::Tab));
        assert_eq!(block.inner.lines[0], "    ");
        assert_eq!(block.inner.cursor_col, 4);
    }

    #[test]
    fn long_line_scrolls_and_cursor_stays_inside_width() {
        let mut block = Input::new();
        type_str(&mut block, &"x".repeat(100));

        let lines = frame(&mut block, 21, None);
        assert_eq!(lines.len(), 1);
        assert!(crate::utils::ansi::visible_width(&lines[0]) <= 20);
        assert!(
            block.inner.cursor_rel_x() < 20,
            "cursor must not leave the field"
        );

        block.process_key(key(KeyCode::Home));
        let _ = frame(&mut block, 21, None);
        assert_eq!(block.inner.cursor_rel_x(), 0);
    }

    #[test]
    fn wide_characters_scroll_by_cells() {
        let mut block = Input::new();
        type_str(&mut block, &"漢".repeat(30)); // 60 cells

        let lines = frame(&mut block, 22, None);
        assert!(crate::utils::ansi::visible_width(&lines[0]) <= 21);
        assert!(block.inner.cursor_rel_x() < 21);
    }

    #[test]
    fn multiline_is_windowed_by_the_block_and_follows_the_cursor() {
        let mut block = Input::new().multiline(true).show_cursor(true);
        for i in 0..30 {
            type_str(&mut block, &format!("row{i}"));
            block.process_key(key(KeyCode::Enter));
        }

        // the cursor is on the last (empty) line
        let lines = frame(&mut block, 30, Some(5));
        assert_eq!(lines.len(), 5);
        assert!(block.calculate_cursor_offset().is_some());
        let (_, row) = block.calculate_cursor_offset().unwrap();
        assert!((row as usize) < 5);
        assert!(lines.iter().any(|l| l.contains('┃')), "scrollbar expected");

        // moving the cursor up scrolls the window up
        for _ in 0..20 {
            block.process_key(key(KeyCode::Up));
        }
        let lines = frame(&mut block, 30, Some(5));
        assert_eq!(lines.len(), 5);
        let (_, row) = block.calculate_cursor_offset().unwrap();
        assert!((row as usize) < 5);
    }

    #[test]
    fn arrows_move_the_cursor_instead_of_scrolling() {
        let mut block = Input::new().multiline(true);
        for i in 0..30 {
            type_str(&mut block, &format!("row{i}"));
            block.process_key(key(KeyCode::Enter));
        }
        let before = block.inner.cursor_line;
        block.process_key(key(KeyCode::Up));
        assert_eq!(block.inner.cursor_line, before - 1);
    }

    #[test]
    fn zero_rows_do_not_panic() {
        let mut block = Input::new().multiline(true);
        type_str(&mut block, "abc");
        let lines = frame(&mut block, 10, Some(0));
        assert!(lines.is_empty());
    }

    #[test]
    fn final_render_prints_the_whole_text() {
        let mut block = Input::new().multiline(true);
        for i in 0..30 {
            type_str(&mut block, &format!("row{i}"));
            block.process_key(key(KeyCode::Enter));
        }
        let lines = block.render_frame_with_viewport(30, None, true);
        assert!(lines.len() >= 30);
    }

    #[test]
    fn secret_never_renders_the_text() {
        let mut block = Input::new().secret(true);
        type_str(&mut block, "hunter2");
        let lines = frame(&mut block, 30, None);
        assert!(!lines[0].contains("hunter2"));
        assert!(lines[0].contains("*******"));
    }

    #[tokio::test]
    async fn history_navigation_restores_previous_entries() {
        const ID: u64 = 0xDEAD_BEEF;
        Input::remove_buffer(ID).await;

        let mut block = Input::new().use_buffer(ID, Some(10));
        type_str(&mut block, "first");
        block.process_key(key(KeyCode::Enter));
        // history is stored by a spawned task
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let mut block = Input::new().use_buffer(ID, Some(10));
        block.process_key(key(KeyCode::Up));
        assert_eq!(block.inner.lines[0], "first");

        Input::remove_buffer(ID).await;
    }
}

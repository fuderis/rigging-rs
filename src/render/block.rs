use super::{
    context::{Command, Context, SubWidgetPosition},
    guard::TerminalGuard,
    scroll,
    widget::{ScrollMode, Widget},
};
use crate::{
    prelude::*,
    state::{State, StateGuard},
    style::{Align, BorderStyle, Margin, Padding, Title},
    utils::ansi,
};

use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    queue,
    style::{Color, SetBackgroundColor, Stylize},
    terminal,
};
use std::{
    borrow::Cow,
    fmt::{Display, Write as FmtWrite},
    io::{self, BufWriter, Write},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{self, interval},
};

/// Cache for horizontal borders.
#[derive(Default)]
struct CachedBorder {
    key: (usize, BorderStyle, Option<Color>, Option<Color>),
    line: String,
}

/// Resolved border layout: which border lines are really drawn.
///
/// Every geometry computation (frame size, cursor offset, overheads) must go through
/// [`Block::layout`], otherwise borders and the cursor drift apart.
#[derive(Debug, Clone, Copy)]
struct Layout {
    /// The top border line is drawn.
    top: bool,
    /// The bottom border line is drawn.
    bottom: bool,
    /// Side border columns are drawn (`top || bottom`).
    border: bool,
}

/// Describes how the content was windowed in the last live frame (needed to map the cursor).
#[derive(Debug, Clone, Copy, Default)]
struct WindowInfo {
    /// The content did not fit and a window of it was drawn.
    active: bool,
    /// Pinned rows at the top / bottom of the content.
    top: usize,
    bottom: usize,
    /// First visible row of the scrollable region and its height.
    offset: usize,
    view: usize,
    /// Total number of content rows.
    lines: usize,
}

impl WindowInfo {
    /// Maps a row of the full content to a row of the drawn content (`None` if scrolled out).
    fn map_row(&self, y: usize) -> Option<usize> {
        if !self.active || y < self.top {
            return Some(y);
        }

        let bottom_start = self.lines.saturating_sub(self.bottom);
        if y >= bottom_start {
            return Some(self.top + self.view + (y - bottom_start));
        }

        let region_row = y - self.top;
        if region_row >= self.offset && region_row < self.offset + self.view {
            Some(self.top + (region_row - self.offset))
        } else {
            None
        }
    }
}

/// Moves the cursor up, skipping `0` (`CSI 0 A` means "1 row" for many terminals).
#[inline]
fn move_up<Wr: Write>(writer: &mut Wr, rows: usize) -> io::Result<()> {
    if rows > 0 {
        queue!(writer, cursor::MoveUp(rows.min(u16::MAX as usize) as u16))?;
    }
    Ok(())
}

/// Moves the cursor down, skipping `0` (`CSI 0 B` means "1 row" for many terminals).
#[inline]
fn move_down<Wr: Write>(writer: &mut Wr, rows: usize) -> io::Result<()> {
    if rows > 0 {
        queue!(writer, cursor::MoveDown(rows.min(u16::MAX as usize) as u16))?;
    }
    Ok(())
}

/// Widget wrapper with built-in styling and rendering methods.
pub struct Block<W: Widget> {
    /// Inner widget.
    pub inner: W,
    /// Widget state controlled by renderer.
    pub state: State<W::State>,
    /// Mutable working state guard passed to the user handler.
    guard: Option<StateGuard<W::State>>,
    /// Set to true if widget has handler.
    pub has_handler: bool,

    /// State of freezing redrawing.
    pub is_frozen: bool,
    /// Forced completion flag.
    pub is_finished_signal: bool,
    /// Terminal cursor display flag.
    pub show_cursor: bool,

    // --- Render Channels ---
    cmd_tx: mpsc::UnboundedSender<Command>,
    cmd_rx: mpsc::UnboundedReceiver<Command>,
    event_tx: mpsc::UnboundedSender<W::Event>,
    event_rx: mpsc::UnboundedReceiver<W::Event>,

    // --- Widget Stylization ---
    pub titles: Vec<Title>,
    pub border: BorderStyle,
    pub border_color: Option<Color>,
    /// Color of the scrollbar drawn by scrollable widgets (`None` = dark grey).
    pub scrollbar_color: Option<Color>,
    pub bg_color: Option<Color>,
    pub blink_color: Option<Color>,
    pub blink_duration: Duration,
    pub margin: Margin,
    pub padding: Padding,
    pub remove_on_finish: bool,

    pub min_width: Option<usize>,
    pub max_width: Option<usize>,
    pub min_height: Option<usize>,
    pub max_height: Option<usize>,
    pub truncate_lines: bool,

    pub no_top_border: bool,
    pub no_bottom_border: bool,

    cached_top_border: Option<CachedBorder>,
    cached_bottom_border: Option<CachedBorder>,
    last_rendered_frame: Option<Vec<String>>,
    /// Scroll offset inside the scrollable region (owned by the Block, not by the widget).
    scroll_offset: usize,
    /// The scroll window follows the end of the content (see `ScrollMode::FollowTail`).
    follow: bool,
    /// Rows of the scrollable region: visible / total during the last windowed frame.
    scroll_view: usize,
    scroll_total: usize,
    window: WindowInfo,
    /// `None` = ask the widget (`Widget::cancel_on_esc`).
    cancellable: Option<bool>,
    cancelled: bool,

    pub(crate) on_key: Option<Box<dyn for<'a> FnMut(&'a mut W, KeyEvent) + Send + Sync + 'static>>,
    pub(crate) on_exit: Option<Box<dyn FnMut() + Send + Sync + 'static>>,
}

impl<W: Widget> Block<W> {
    /// Creates new `Block` with specified widget and initial state.
    pub fn new(inner: W, initial_state: W::State) -> Self {
        let (state, guard) = State::new(initial_state);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        Self {
            inner,
            state,
            guard: Some(guard),
            has_handler: false,

            cmd_tx,
            cmd_rx,
            event_tx,
            event_rx,

            is_frozen: false,
            is_finished_signal: false,
            show_cursor: false,

            titles: Vec::new(),
            border: BorderStyle::None,
            border_color: None,
            scrollbar_color: None,
            bg_color: None,
            blink_color: None,
            blink_duration: Duration::from_millis(600),
            margin: Margin::default(),
            padding: Padding {
                right: 1,
                ..Default::default()
            },
            remove_on_finish: false,

            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            truncate_lines: false,

            no_top_border: false,
            no_bottom_border: false,

            cached_top_border: None,
            cached_bottom_border: None,
            last_rendered_frame: None,
            scroll_offset: 0,
            follow: true,
            scroll_view: 0,
            scroll_total: 0,
            window: WindowInfo::default(),
            cancellable: None,
            cancelled: false,

            on_key: None,
            on_exit: None,
        }
    }

    /// Registers asynchronous user handler.
    ///
    /// A `Context` is passed to the task, which owns the `StateGuard` for the lifetime of the context.
    pub fn handler<F, Fut>(mut self, f: F) -> Self
    where
        F: FnOnce(Context<W::State, W::Event>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        if self.has_handler {
            panic!("There is already a handler: allowed only one rendering handler!");
        }
        self.has_handler = true;

        let guard = self
            .guard
            .take()
            .expect("StateGuard must be present when registering handler");
        let cmd_tx = self.cmd_tx.clone();
        let event_tx = self.event_tx.clone();

        tokio::spawn(async move {
            let ctx = Context {
                state: guard,
                tx: cmd_tx,
                event_tx,
            };
            f(ctx).await;
        });

        self
    }

    /// Modifies the initial widget state before rendering starts.
    ///
    /// Has no effect once a [`handler`](Self::handler) took ownership of the state.
    pub fn with_state(mut self, f: impl FnOnce(&mut W::State)) -> Self {
        if let Some(guard) = self.guard.as_mut() {
            f(&mut **guard);
            guard.sync();
        }
        self
    }

    // --- Fluent Builders ---

    pub fn show_cursor(mut self, show: bool) -> Self {
        self.show_cursor = show;
        self
    }

    pub fn on_key<F>(mut self, f: F) -> Self
    where
        F: FnMut(&mut W, KeyEvent) + Send + Sync + 'static,
    {
        self.on_key = Some(Box::new(f));
        self
    }

    pub fn on_exit<F>(mut self, f: F) -> Self
    where
        F: FnMut() + Send + Sync + 'static,
    {
        self.on_exit = Some(Box::new(f));
        self
    }

    pub fn width(mut self, width: usize) -> Self {
        self.min_width = Some(width);
        self.max_width = Some(width);
        self
    }

    pub fn min_width(mut self, width: usize) -> Self {
        self.min_width = Some(width);
        self
    }

    pub fn max_width(mut self, width: usize) -> Self {
        self.max_width = Some(width);
        self
    }

    pub fn height(mut self, height: usize) -> Self {
        self.min_height = Some(height);
        self.max_height = Some(height);
        self
    }

    pub fn min_height(mut self, height: usize) -> Self {
        self.min_height = Some(height);
        self
    }

    pub fn max_height(mut self, height: usize) -> Self {
        self.max_height = Some(height);
        self
    }

    pub fn truncate_lines(mut self, enable: bool) -> Self {
        self.truncate_lines = enable;
        self
    }

    pub fn clear_after(mut self, clear: bool) -> Self {
        self.remove_on_finish = clear;
        self
    }

    pub fn no_top_border(mut self, hide: bool) -> Self {
        self.no_top_border = hide;
        self
    }

    pub fn no_bottom_border(mut self, hide: bool) -> Self {
        self.no_bottom_border = hide;
        self
    }

    pub fn title(mut self, title: impl Display, align: Align) -> Self {
        self.titles.push(Title {
            text: title.to_string(),
            align,
        });
        self
    }

    pub fn background_color(mut self, color: Color) -> Self {
        self.bg_color = Some(color);
        self.invalidate_border_cache();
        self
    }

    pub fn blink_color(mut self, color: Color) -> Self {
        self.blink_color = Some(color);
        self
    }

    pub fn blink_duration(mut self, duration: Duration) -> Self {
        self.blink_duration = duration;
        self
    }

    pub fn padding(mut self, padding: Padding) -> Self {
        self.padding = padding;
        self
    }

    pub fn padding_ver(mut self, padding: usize) -> Self {
        self.padding.top = padding;
        self.padding.bottom = padding;
        self
    }

    pub fn padding_hor(mut self, padding: usize) -> Self {
        self.padding.left = padding;
        self.padding.right = padding;
        self
    }

    pub fn padding_top(mut self, padding: usize) -> Self {
        self.padding.top = padding;
        self
    }

    pub fn padding_right(mut self, padding: usize) -> Self {
        self.padding.right = padding;
        self
    }

    pub fn padding_bottom(mut self, padding: usize) -> Self {
        self.padding.bottom = padding;
        self
    }

    pub fn padding_left(mut self, padding: usize) -> Self {
        self.padding.left = padding;
        self
    }

    pub fn margin(mut self, margin: Margin) -> Self {
        self.margin = margin;
        self
    }

    pub fn margin_ver(mut self, margin: usize) -> Self {
        self.margin.top = margin;
        self.margin.bottom = margin;
        self
    }

    pub fn margin_hor(mut self, margin: usize) -> Self {
        self.margin.left = margin;
        self.margin.right = margin;
        self
    }

    pub fn margin_top(mut self, margin: usize) -> Self {
        self.margin.top = margin;
        self
    }

    pub fn margin_right(mut self, margin: usize) -> Self {
        self.margin.right = margin;
        self
    }

    pub fn margin_bottom(mut self, margin: usize) -> Self {
        self.margin.bottom = margin;
        self
    }

    pub fn margin_left(mut self, margin: usize) -> Self {
        self.margin.left = margin;
        self
    }

    pub fn border_style(mut self, border: BorderStyle) -> Self {
        self.border = border;
        self.invalidate_border_cache();
        self
    }

    /// Enables or disables cancelling the widget with `Esc` (`render()` then returns `None`).
    ///
    /// Without this call the widget decides ([`Widget::cancel_on_esc`]): interactive widgets are cancellable,
    /// passive ones (`Text`, `ProgressBar`, `Print`) are not.
    pub fn cancellable(mut self, enable: bool) -> Self {
        self.cancellable = Some(enable);
        self
    }

    /// Returns `true` once the widget was cancelled with `Esc`.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Sets the color of the scrollbar shown when the content does not fit the screen.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use rigging::{Color, widgets::SelectMenu};
    ///
    /// # async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    /// let items: Vec<String> = (1..=100).map(|i| format!("Option {i}")).collect();
    /// let picked = SelectMenu::new("Pick:", items)
    ///     .scrollbar_color(Color::Cyan)
    ///     .render()
    ///     .await?;
    /// # let _ = picked;
    /// # Ok(())
    /// # }
    /// ```
    pub fn scrollbar_color(mut self, color: Color) -> Self {
        self.scrollbar_color = Some(color);
        self
    }

    pub fn border_color(mut self, color: Color) -> Self {
        self.border_color = Some(color);
        self.invalidate_border_cache();
        self
    }

    #[inline]
    fn invalidate_border_cache(&mut self) {
        self.cached_top_border = None;
        self.cached_bottom_border = None;
    }

    // --- Size Calculations & Formatting ---

    /// Resolves which border lines are drawn (single source of truth for all geometry).
    fn layout(&self) -> Layout {
        let has_top_titles = self
            .titles
            .iter()
            .any(|t| matches!(t.align, Align::TopLeft | Align::TopCenter | Align::TopRight));
        let has_bot_titles = self.titles.iter().any(|t| {
            matches!(
                t.align,
                Align::BottomLeft | Align::BottomCenter | Align::BottomRight
            )
        });

        let top = !self.no_top_border && (self.border != BorderStyle::None || has_top_titles);
        let bottom = !self.no_bottom_border && (self.border != BorderStyle::None || has_bot_titles);

        Layout {
            top,
            bottom,
            border: top || bottom,
        }
    }

    /// Number of rows taken around the content: margins, padding and border lines.
    pub fn vertical_overhead(&self) -> usize {
        let layout = self.layout();
        self.margin.top
            + self.margin.bottom
            + self.padding.top
            + self.padding.bottom
            + usize::from(layout.top)
            + usize::from(layout.bottom)
    }

    /// Number of columns taken around the content: margins, padding and side borders.
    pub fn horizontal_overhead(&self) -> usize {
        let border_x = if self.layout().border { 2 } else { 0 };
        border_x + self.margin.left + self.margin.right + self.padding.left + self.padding.right
    }

    /// Cursor position `(col, row)` relative to the top-left corner of the frame.
    pub fn calculate_cursor_offset(&self) -> Option<(u16, u16)> {
        if !self.show_cursor {
            return None;
        }

        let (rel_x, content_y) = self.inner.cursor_position()?;
        // the cursor is hidden while its row is scrolled out of the window
        let rel_y = self.window.map_row(content_y)?;
        let layout = self.layout();

        let cursor_x =
            self.margin.left + usize::from(layout.border) + self.padding.left + rel_x;
        let cursor_y = self.margin.top + usize::from(layout.top) + self.padding.top + rel_y;

        Some((
            cursor_x.min(u16::MAX as usize) as u16,
            cursor_y.min(u16::MAX as usize) as u16,
        ))
    }

    #[inline]
    fn write_repeat_char(buf: &mut String, ch: char, count: usize) {
        for _ in 0..count {
            buf.push(ch);
        }
    }

    fn apply_bg_to_buf(&self, text: &str, buf: &mut String) {
        let Some(bg) = self.bg_color else {
            buf.push_str(text);
            return;
        };

        // crossterm knows every `Color` variant (named, ANSI 256 and RGB)
        let bg_code = SetBackgroundColor(bg).to_string();
        buf.push_str(&bg_code);

        // any reset inside the text would also drop the background: restore it right after
        let mut body = text.replace("\x1b[0m", &format!("\x1b[0m{bg_code}"));
        body = body.replace("\x1b[m", &format!("\x1b[m{bg_code}"));
        body = body.replace("\x1b[49m", &format!("\x1b[49m{bg_code}"));
        buf.push_str(&body);

        buf.push_str("\x1b[49m");
    }

    fn render_border_line(
        &self,
        left_corner: char,
        right_corner: char,
        h_symbol: char,
        target_aligns: (Align, Align, Align),
        inner_w: usize,
        border_col: Color,
    ) -> String {
        let mut out = String::with_capacity(inner_w + self.margin.left + 32);
        Self::write_repeat_char(&mut out, ' ', self.margin.left);

        let filtered_titles: Vec<_> = self
            .titles
            .iter()
            .filter(|t| {
                t.align == target_aligns.0
                    || t.align == target_aligns.1
                    || t.align == target_aligns.2
            })
            .collect();

        let mut line_raw = String::with_capacity(inner_w + 32);

        if filtered_titles.is_empty() {
            let _ = write!(line_raw, "{}", left_corner.with(border_col));
            let mut h_str = String::with_capacity(inner_w);
            Self::write_repeat_char(&mut h_str, h_symbol, inner_w);
            let _ = write!(line_raw, "{}", h_str.with(border_col));
            let _ = write!(line_raw, "{}", right_corner.with(border_col));

            self.apply_bg_to_buf(&line_raw, &mut out);
            return out;
        }

        let lefts: Vec<_> = filtered_titles
            .iter()
            .filter(|t| t.align == target_aligns.0)
            .copied()
            .collect();
        let centers: Vec<_> = filtered_titles
            .iter()
            .filter(|t| t.align == target_aligns.1)
            .copied()
            .collect();
        let rights: Vec<_> = filtered_titles
            .iter()
            .filter(|t| t.align == target_aligns.2)
            .copied()
            .collect();

        let format_group = |group: &[&Title]| -> String {
            let mut s = String::new();
            for t in group {
                s.push_str(&t.text);
            }
            s
        };

        let mut left_str = format_group(&lefts);
        let mut center_str = format_group(&centers);
        let mut right_str = format_group(&rights);

        let mut left_w = ansi::visible_width(&left_str);
        let mut center_w = ansi::visible_width(&center_str);
        let mut right_w = ansi::visible_width(&right_str);

        // titles must never be wider than the border line: trim center, then right, then left
        if left_w + center_w + right_w > inner_w {
            center_str = ansi::truncate_str(&center_str, inner_w.saturating_sub(left_w + right_w));
            center_w = ansi::visible_width(&center_str);
        }
        if left_w + center_w + right_w > inner_w {
            right_str = ansi::truncate_str(&right_str, inner_w.saturating_sub(left_w + center_w));
            right_w = ansi::visible_width(&right_str);
        }
        if left_w + center_w + right_w > inner_w {
            left_str = ansi::truncate_str(&left_str, inner_w.saturating_sub(center_w + right_w));
            left_w = ansi::visible_width(&left_str);
        }

        // free cells between the titles; the gaps always add up to exactly this value,
        // so the border line is never longer or shorter than the frame
        let free = inner_w.saturating_sub(left_w + center_w + right_w);

        let left_gap = if center_w > 0 {
            (inner_w.saturating_sub(center_w) / 2)
                .saturating_sub(left_w)
                .min(free)
        } else {
            free
        };

        let right_gap = free - left_gap;

        let mut left_gap_str = String::with_capacity(left_gap);
        Self::write_repeat_char(&mut left_gap_str, h_symbol, left_gap);

        let mut right_gap_str = String::with_capacity(right_gap);
        Self::write_repeat_char(&mut right_gap_str, h_symbol, right_gap);

        let _ = write!(
            line_raw,
            "{}{}{}{}{}{}{}",
            left_corner.with(border_col),
            left_str,
            left_gap_str.with(border_col),
            center_str,
            right_gap_str.with(border_col),
            right_str,
            right_corner.with(border_col)
        );

        self.apply_bg_to_buf(&line_raw, &mut out);
        out
    }

    fn get_cached_border(&mut self, is_top: bool, inner_w: usize, border_col: Color) -> String {
        let key = (inner_w, self.border, self.border_color, self.bg_color);

        let cache_ref = if is_top {
            &self.cached_top_border
        } else {
            &self.cached_bottom_border
        };

        if let Some(c) = cache_ref {
            if c.key == key {
                return c.line.clone();
            }
        }

        let (tl, tr, bl, br, h, _) = self.border.as_chars();
        let line = if is_top {
            self.render_border_line(
                tl,
                tr,
                h,
                (Align::TopLeft, Align::TopCenter, Align::TopRight),
                inner_w,
                border_col,
            )
        } else {
            self.render_border_line(
                bl,
                br,
                h,
                (Align::BottomLeft, Align::BottomCenter, Align::BottomRight),
                inner_w,
                border_col,
            )
        };

        let cache_mut = if is_top {
            &mut self.cached_top_border
        } else {
            &mut self.cached_bottom_border
        };

        *cache_mut = Some(CachedBorder {
            key,
            line: line.clone(),
        });

        line
    }

    /// Renders the widget into a ready-to-print frame (borders, padding, margins and background applied).
    ///
    /// The frame is **never taller** than `min(max_height, viewport_height)` and **never wider**
    /// than `available_width - 1`, so it can be drawn with relative cursor movements without tearing.
    pub fn render_frame_with_viewport(
        &mut self,
        available_width: usize,
        viewport_height: Option<usize>,
        is_final: bool,
    ) -> Vec<String> {
        let state_arc = self.state.get();

        let pad = self.padding;
        let mar = self.margin;
        let border_col = self.border_color.unwrap_or(Color::DarkGrey);

        let layout = self.layout();
        let has_top_line = layout.top;
        let has_bot_line = layout.bottom;
        let has_border = layout.border;

        let border_overhead = if has_border { 2 } else { 0 };
        let total_horiz_overhead = border_overhead + pad.left + pad.right + mar.left + mar.right;

        let safe_term_cols = available_width.saturating_sub(1);
        let mut max_allowed_inner = safe_term_cols.saturating_sub(total_horiz_overhead);

        if let Some(max_w) = self.max_width {
            let user_max_content = max_w.saturating_sub(border_overhead + pad.left + pad.right);
            max_allowed_inner = max_allowed_inner.min(user_max_content);
        }

        let vert_overhead = self.vertical_overhead();

        // a frame must fit both the user limit and the visible window
        let height_limit = match (self.max_height, viewport_height) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let max_text_rows = height_limit.map(|h| h.saturating_sub(vert_overhead));

        let widget_width = if self.truncate_lines {
            None
        } else {
            Some(max_allowed_inner)
        };

        let mut content_lines =
            Self::normalize_lines(self.inner.render_frame(&state_arc, widget_width, is_final));

        // The Block owns scrolling: if the content is taller than the window, show a window of it
        // and draw the scrollbar. The final frame is always printed completely.
        self.window = WindowInfo::default();
        self.scroll_view = 0;
        self.scroll_total = 0;

        if !is_final {
            if let Some(rows) = max_text_rows {
                if content_lines.len() > rows {
                    // the scrollbar takes one column: lay the widget out again for the narrower area
                    if let Some(w) = widget_width {
                        content_lines = Self::normalize_lines(self.inner.render_frame(
                            &state_arc,
                            Some(w.saturating_sub(1).max(1)),
                            is_final,
                        ));
                    }

                    if content_lines.len() > rows {
                        content_lines = self.apply_scroll_window(content_lines, rows, widget_width);
                    }
                }
            }
        }
        let view_rows = if self.window.active {
            self.scroll_view
        } else {
            content_lines.len()
        };
        self.inner.on_viewport(view_rows);

        // min height: pad with empty rows (but never beyond the viewport)
        if let Some(mut min_rows) = self.min_height.map(|h| h.saturating_sub(vert_overhead)) {
            if let Some(max_rows) = max_text_rows {
                min_rows = min_rows.min(max_rows);
            }
            while content_lines.len() < min_rows {
                content_lines.push(String::new());
            }
        }

        let actual_content_w = content_lines
            .iter()
            .map(|l| ansi::visible_width(l))
            .max()
            .unwrap_or(0);

        let calc_titles_w = |aligns: (Align, Align, Align)| -> usize {
            self.titles
                .iter()
                .filter(|t| t.align == aligns.0 || t.align == aligns.1 || t.align == aligns.2)
                .map(|t| ansi::visible_width(&t.text))
                .sum()
        };

        let top_w = calc_titles_w((Align::TopLeft, Align::TopCenter, Align::TopRight));
        let bot_w = calc_titles_w((Align::BottomLeft, Align::BottomCenter, Align::BottomRight));

        let mut inner_w = (actual_content_w + pad.left + pad.right).max(top_w.max(bot_w));

        if let Some(min_w) = self.min_width {
            let min_inner = min_w.saturating_sub(border_overhead);
            inner_w = inner_w.max(min_inner);
        }

        inner_w = inner_w.min(max_allowed_inner + pad.left + pad.right);

        let (_, _, _, _, _, v) = self.border.as_chars();
        let mut lines = Vec::with_capacity(content_lines.len() + vert_overhead);

        for _ in 0..mar.top {
            lines.push(String::new());
        }

        if has_top_line {
            lines.push(self.get_cached_border(true, inner_w, border_col));
        }

        let mut empty_inside = String::with_capacity(inner_w);
        Self::write_repeat_char(&mut empty_inside, ' ', inner_w);

        for _ in 0..pad.top {
            let mut line_buf = String::with_capacity(inner_w + mar.left + 16);
            Self::write_repeat_char(&mut line_buf, ' ', mar.left);

            if has_border {
                let mut row = String::with_capacity(inner_w + 16);
                let _ = write!(
                    row,
                    "{}{}{}",
                    v.with(border_col),
                    empty_inside,
                    v.with(border_col)
                );
                self.apply_bg_to_buf(&row, &mut line_buf);
            } else {
                self.apply_bg_to_buf(&empty_inside, &mut line_buf);
            }
            lines.push(line_buf);
        }

        let actual_text_area_w = inner_w.saturating_sub(pad.left + pad.right);

        for line in content_lines {
            let mut safe_line: Cow<str> = Cow::Borrowed(&line);
            let mut line_w = ansi::visible_width(&safe_line);

            // a line wider than the text area would push the right border away
            if line_w > actual_text_area_w {
                safe_line = Cow::Owned(ansi::truncate_str(&safe_line, actual_text_area_w));
                line_w = ansi::visible_width(&safe_line);
            }

            let right_space = actual_text_area_w.saturating_sub(line_w);

            let mut inner_line = String::with_capacity(inner_w + 32);
            Self::write_repeat_char(&mut inner_line, ' ', pad.left);
            inner_line.push_str(&safe_line);
            if safe_line.contains('\x1b') {
                // styles (underline, reverse...) must not leak into the padding and the border
                inner_line.push_str("\x1b[0m");
            }
            Self::write_repeat_char(&mut inner_line, ' ', right_space);
            Self::write_repeat_char(&mut inner_line, ' ', pad.right);

            let mut line_buf = String::with_capacity(inner_w + mar.left + 32);
            Self::write_repeat_char(&mut line_buf, ' ', mar.left);

            if has_border {
                let mut row = String::with_capacity(inner_w + 32);
                let _ = write!(
                    row,
                    "{}{}{}",
                    v.with(border_col),
                    inner_line,
                    v.with(border_col)
                );
                self.apply_bg_to_buf(&row, &mut line_buf);
            } else {
                self.apply_bg_to_buf(&inner_line, &mut line_buf);
            }
            lines.push(line_buf);
        }

        for _ in 0..pad.bottom {
            let mut line_buf = String::with_capacity(inner_w + mar.left + 16);
            Self::write_repeat_char(&mut line_buf, ' ', mar.left);

            if has_border {
                let mut row = String::with_capacity(inner_w + 16);
                let _ = write!(
                    row,
                    "{}{}{}",
                    v.with(border_col),
                    empty_inside,
                    v.with(border_col)
                );
                self.apply_bg_to_buf(&row, &mut line_buf);
            } else {
                self.apply_bg_to_buf(&empty_inside, &mut line_buf);
            }
            lines.push(line_buf);
        }

        if has_bot_line {
            lines.push(self.get_cached_border(false, inner_w, border_col));
        }

        for _ in 0..mar.bottom {
            lines.push(String::new());
        }

        lines
    }

    /// Normalizes line breaks and tabs BEFORE widths are measured,
    /// otherwise the border is computed for a narrower text than the one that is printed.
    fn normalize_lines(raw_lines: Vec<String>) -> Vec<String> {
        let mut lines: Vec<String> = Vec::with_capacity(raw_lines.len());
        for line in raw_lines {
            let normalized = if line.contains('\t') || line.contains('\r') {
                line.replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .replace('\t', "    ")
            } else {
                line
            };
            lines.extend(normalized.split('\n').map(str::to_owned));
        }
        lines
    }

    /// Cuts `lines` to `rows` rows: pinned rows stay, the rest is a scrollable window with a scrollbar.
    fn apply_scroll_window(
        &mut self,
        lines: Vec<String>,
        rows: usize,
        widget_width: Option<usize>,
    ) -> Vec<String> {
        /// Rows that always stay scrollable, however tall the pinned areas are.
        const MIN_VIEW: usize = 3;

        let n = lines.len();
        let (pinned_top, pinned_bottom) = self.inner.pinned_rows();

        let min_view = MIN_VIEW.min(rows);
        let bottom = pinned_bottom.min(n).min(rows.saturating_sub(min_view));
        let top = pinned_top
            .min(n - bottom)
            .min(rows.saturating_sub(min_view + bottom));

        let view = rows - top - bottom;
        let total = n - top - bottom;
        let max_offset = scroll::max_offset(total, view);

        let mut offset = if self.inner.scroll_mode() == ScrollMode::FollowTail && self.follow {
            max_offset
        } else {
            self.scroll_offset
        };

        // keep the focused rows (selected item, cursor line) visible
        let focus = self
            .inner
            .focus_rows()
            .or_else(|| self.inner.cursor_position().map(|(_, y)| (y, y + 1)));
        if let Some((focus_start, focus_end)) = focus {
            let start = focus_start.max(top);
            let end = focus_end.min(n - bottom);
            if end > start {
                offset = scroll::ensure_visible(offset, start - top, end - top, view);
            }
        }

        offset = offset.min(max_offset);

        self.scroll_offset = offset;
        self.scroll_view = view;
        self.scroll_total = total;
        self.window = WindowInfo {
            active: true,
            top,
            bottom,
            offset,
            view,
            lines: n,
        };

        let visible = scroll::window(&lines[top..n - bottom], offset, view);
        let with_bar =
            scroll::with_scrollbar(visible, widget_width, offset, total, self.scrollbar_color);

        let mut out = Vec::with_capacity(top + with_bar.len() + bottom);
        out.extend_from_slice(&lines[..top]);
        out.extend(with_bar);
        out.extend_from_slice(&lines[n - bottom..]);
        out
    }

    /// Scrolls the window by a key action. Returns `true` if the window moved.
    fn scroll_by(&mut self, action: scroll::ScrollAction) -> bool {
        let max_offset = scroll::max_offset(self.scroll_total, self.scroll_view);
        if max_offset == 0 {
            return false;
        }

        let current = if self.inner.scroll_mode() == ScrollMode::FollowTail && self.follow {
            max_offset
        } else {
            self.scroll_offset.min(max_offset)
        };

        let next = scroll::apply(current, action, self.scroll_total, self.scroll_view);

        // reaching the bottom resumes following the stream
        self.follow = next >= max_offset;
        self.scroll_offset = next;
        next != current
    }

    fn is_cancellable(&self) -> bool {
        self.cancellable
            .unwrap_or_else(|| self.inner.cancel_on_esc())
    }

    /// Feeds one key press through the same path as the render loop and returns `true`
    /// if the frame must be redrawn because of the Block's own handling (scrolling, cancel).
    ///
    /// Order: `Esc` cancels (if the widget is cancellable) -> widget `handle_key` -> `on_key` callback
    /// -> scroll keys (unless the widget uses the navigation keys itself).
    /// `Ctrl+C` is handled by the render loop.
    pub fn process_key(&mut self, key: KeyEvent) -> bool {
        // Windows and the kitty keyboard protocol also report releases:
        // handling them would confirm/submit a widget twice
        if self.is_frozen || key.kind == KeyEventKind::Release {
            return false;
        }

        if key.code == KeyCode::Esc && self.is_cancellable() {
            self.cancelled = true;
            return true;
        }

        self.inner.handle_key(key);

        if let Some(ref mut handler) = self.on_key {
            handler(&mut self.inner, key);
        }

        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if plain && !self.inner.uses_navigation_keys() {
            if let Some(action) = scroll::action_for(&key, true) {
                return self.scroll_by(action);
            }
        }

        false
    }

    // --- Dynamic Terminal Control ---

    /// Makes room for a frame of `target_height` rows below the cursor.
    ///
    /// The cursor must stand on the first row of the previous frame (`prev_height` rows,
    /// or on the row where the new frame starts if `prev_height == 0`) and is returned there.
    /// `target_height` must not exceed the terminal height.
    pub(crate) fn prepare_viewport<Writer: Write>(
        writer: &mut Writer,
        prev_height: usize,
        target_height: usize,
    ) -> Result<(), Error> {
        if target_height > prev_height {
            let needed = target_height - prev_height;

            // go down to the very bottom of the already drawn frame (if there was one)
            move_down(writer, prev_height.saturating_sub(1))?;

            // punch required number of new lines down through \r\n
            for _ in 0..needed {
                queue!(writer, crossterm::style::Print("\r\n"))?;
            }

            // return exactly to the top point (the beginning of our block)
            let total_down = if prev_height > 0 {
                (prev_height - 1) + needed
            } else {
                needed
            };

            move_up(writer, total_down)?;
            queue!(writer, cursor::MoveToColumn(0))?;
            writer.flush()?;
        }
        Ok(())
    }

    /// Clears `prev_height` rows starting from the cursor row; the cursor returns to the first row.
    pub(crate) fn clear_previous_frame<Writer: Write>(
        writer: &mut Writer,
        prev_height: usize,
    ) -> Result<(), Error> {
        if prev_height == 0 {
            return Ok(());
        }

        queue!(writer, cursor::MoveToColumn(0))?;
        for i in 0..prev_height {
            queue!(writer, terminal::Clear(terminal::ClearType::CurrentLine))?;
            if i < prev_height - 1 {
                queue!(writer, cursor::MoveDown(1), cursor::MoveToColumn(0))?;
            }
        }

        move_up(writer, prev_height - 1)?;
        queue!(writer, cursor::MoveToColumn(0))?;
        writer.flush().map_err(Error::from)
    }

    /// Erases a frame of `height` rows printed by [`print_lines_final`](Self::print_lines_final).
    ///
    /// After `print_lines_final` the cursor stands **below** the frame; this moves it back to the
    /// first row of the frame and wipes everything from there down.
    pub(crate) fn erase_printed_frame<Writer: Write>(
        writer: &mut Writer,
        height: usize,
    ) -> Result<(), Error> {
        if height == 0 {
            return Ok(());
        }

        queue!(writer, cursor::MoveToColumn(0))?;
        move_up(writer, height)?;
        queue!(
            writer,
            cursor::MoveToColumn(0),
            terminal::Clear(terminal::ClearType::FromCursorDown)
        )?;
        writer.flush().map_err(Error::from)
    }

    /// Draws a live frame in place; the cursor ends on the first row of the frame.
    pub(crate) fn print_lines_dynamic<Writer: Write>(
        writer: &mut Writer,
        lines: &[String],
    ) -> Result<(), Error> {
        if lines.is_empty() {
            return Ok(());
        }

        for (i, line) in lines.iter().enumerate() {
            queue!(
                writer,
                cursor::MoveToColumn(0),
                terminal::Clear(terminal::ClearType::CurrentLine),
                crossterm::style::Print(line)
            )?;

            if i < lines.len() - 1 {
                queue!(writer, cursor::MoveDown(1), cursor::MoveToColumn(0))?;
            }
        }

        move_up(writer, lines.len() - 1)?;
        queue!(writer, cursor::MoveToColumn(0))?;

        writer.flush().map_err(Error::from)
    }

    /// Prints a frame into the normal terminal flow (the terminal scrolls as needed);
    /// the cursor ends on the row **below** the frame.
    pub(crate) fn print_lines_final<Writer: Write>(
        writer: &mut Writer,
        lines: &[String],
    ) -> Result<(), Error> {
        if lines.is_empty() {
            return Ok(());
        }

        for (i, line) in lines.iter().enumerate() {
            queue!(
                writer,
                cursor::MoveToColumn(0),
                terminal::Clear(terminal::ClearType::CurrentLine),
                crossterm::style::Print(line)
            )?;

            if i < lines.len() - 1 {
                queue!(writer, crossterm::style::Print("\r\n"))?;
            }
        }

        queue!(writer, crossterm::style::Print("\r\n"))?;
        writer.flush().map_err(Error::from)
    }

    // --- Main Rendering Cycle ---

    /// Renders block to the specified Writer (compatible method for `push_sub_widget').
    pub async fn render_to(
        self,
        stdout: &mut io::BufWriter<io::Stdout>,
        _prev_height: usize,
    ) -> Result<(Option<W::Output>, Vec<String>), Error> {
        self.render_with_writer(stdout).await
    }

    /// Entry point for launching widget rendering.
    pub async fn render(self) -> Result<Option<W::Output>, Error> {
        let mut stdout = BufWriter::with_capacity(1024, io::stdout());
        let (output, _) = self.render_with_writer(&mut stdout).await?;
        Ok(output)
    }

    /// Runs the render loop.
    ///
    /// Returns the widget output and the lines of the final frame. If the final frame was
    /// printed (`clear_after(false)`), the cursor is left on the row **below** it.
    pub async fn render_with_writer(
        mut self,
        mut stdout: &mut io::BufWriter<io::Stdout>,
    ) -> Result<(Option<W::Output>, Vec<String>), Error> {
        // guards are re-entrant: a finished sub-widget no longer breaks the terminal of its parent
        let _terminal_guard = TerminalGuard::new(true);

        let mut prev_height = 0;
        let mut first_render = true;

        let mut fps_ticker = interval(Duration::from_millis(16));
        let mut needs_redraw = false;

        loop {
            fps_ticker.tick().await;

            // control commands
            while let Ok(cmd) = self.cmd_rx.try_recv() {
                match cmd {
                    Command::Invalidate => needs_redraw = true,
                    Command::Freeze => self.is_frozen = true,
                    Command::Resume => {
                        self.is_frozen = false;
                        needs_redraw = true;
                    }
                    Command::Finish => self.is_finished_signal = true,
                    Command::PushSubWidget {
                        runner,
                        position,
                        keep_rendered,
                        reply,
                    } => {
                        let (term_cols, term_rows) = terminal::size().unwrap_or((80, 24));

                        match position {
                            SubWidgetPosition::Below => {
                                // commit the parent's frame to the terminal flow:
                                // it stays above the sub-widget, the parent continues below it later
                                Self::clear_previous_frame(&mut stdout, prev_height)?;

                                let frame = match self.last_rendered_frame.take() {
                                    Some(lines) => lines,
                                    None => self.render_frame_with_viewport(
                                        term_cols as usize,
                                        Some(term_rows as usize),
                                        false,
                                    ),
                                };
                                Self::print_lines_final(&mut stdout, &frame)?;
                            }
                            SubWidgetPosition::Above | SubWidgetPosition::Replace => {
                                // clearing parent's frame to free up space
                                Self::clear_previous_frame(&mut stdout, prev_height)?;
                            }
                        }
                        prev_height = 0;

                        // executing a subwidget (the cursor is left below its final frame, if any)
                        let (res, sub_lines) = runner(&mut *stdout, prev_height).await?;
                        let _ = reply.send(res);

                        // erase the subwidget
                        if !keep_rendered || position == SubWidgetPosition::Replace {
                            Self::erase_printed_frame(&mut stdout, sub_lines.len())?;
                        }

                        first_render = true;
                        needs_redraw = true;
                    }
                }
            }

            // handling user events for a widget
            while let Ok(ev) = self.event_rx.try_recv() {
                self.inner.handle_event(ev);
            }

            // keyboard and terminal events
            while event::poll(Duration::from_secs(0))? {
                match event::read()? {
                    Event::Key(key) => {
                        // Windows and the kitty keyboard protocol also report releases:
                        // handling them would confirm/submit a widget twice
                        if key.kind == KeyEventKind::Release {
                            continue;
                        }

                        // `Ctrl+C` belongs to the Block and never reaches the widget
                        let is_ctrl_c = key.code == KeyCode::Char('c')
                            && key.modifiers.contains(KeyModifiers::CONTROL);

                        if !is_ctrl_c && self.process_key(key) {
                            needs_redraw = true;
                        }

                        if is_ctrl_c {
                            Self::clear_previous_frame(&mut stdout, prev_height)?;
                            prev_height = 0;

                            // destructors are not run by `process::exit`: restore the terminal by hand
                            TerminalGuard::restore_now();

                            if let Some(ref mut handler) = self.on_exit {
                                handler();

                                // the handler returned: the widget goes on, so take the terminal back
                                TerminalGuard::reacquire(self.show_cursor);
                                first_render = true;
                            } else {
                                std::process::exit(0);
                            }
                        }
                    }

                    Event::Resize(cols, rows) => {
                        self.invalidate_border_cache();
                        self.last_rendered_frame = None;
                        self.inner.on_resize(cols, rows);

                        // wipe the old frame from its first row down and redraw it right there
                        // (jumping to (0, 0) would overwrite the output printed above the widget)
                        Self::clear_previous_frame(&mut stdout, prev_height)?;
                        queue!(
                            stdout,
                            cursor::MoveToColumn(0),
                            terminal::Clear(terminal::ClearType::FromCursorDown)
                        )?;
                        stdout.flush()?;

                        prev_height = 0;
                        first_render = true;
                    }

                    _ => {}
                }
            }

            let (term_cols, term_rows) = terminal::size().unwrap_or((80, 24));
            let (term_cols, term_rows) = (term_cols as usize, term_rows as usize);

            // check shutdown signal
            if self.cancelled
                || self.is_finished_signal
                || (!self.has_handler && self.inner.is_finished())
            {
                break;
            }

            // redrawing frame
            if !self.is_frozen && (self.inner.is_changed() || needs_redraw || first_render) {
                let forced = first_render;
                first_render = false;
                needs_redraw = false;

                let lines = self.render_frame_with_viewport(term_cols, Some(term_rows), false);

                // identical frame: skip the terminal writes (no flicker), only the cursor may move
                let same = !forced
                    && prev_height == lines.len()
                    && self.last_rendered_frame.as_deref() == Some(lines.as_slice());

                if !same {
                    Self::prepare_viewport(&mut stdout, prev_height, lines.len())?;
                    Self::clear_previous_frame(&mut stdout, prev_height)?;
                    Self::print_lines_dynamic(&mut stdout, &lines)?;
                    prev_height = lines.len();
                    self.last_rendered_frame = Some(lines);
                }

                // positioning cursor
                let cursor_pos = if self.show_cursor {
                    self.calculate_cursor_offset()
                } else {
                    None
                };

                match cursor_pos {
                    Some((col, row)) => {
                        queue!(stdout, cursor::MoveToColumn(col))?;
                        move_down(&mut stdout, row as usize)?;
                        queue!(stdout, cursor::Show)?;
                    }
                    None => {
                        queue!(stdout, cursor::Hide)?;
                    }
                }
                stdout.flush()?;

                // the way back is queued and goes out together with the next frame
                if let Some((_, row)) = cursor_pos {
                    move_up(&mut stdout, row as usize)?;
                }
            }
        }

        // final render
        let final_lines = if !self.remove_on_finish {
            let (term_cols, term_rows) = terminal::size().unwrap_or((80, 24));

            // run blink animation (not after a cancel)
            let blink = self.blink_color.filter(|_| !self.cancelled);
            if let Some(blink_col) = blink {
                let original_bg = self.bg_color.unwrap_or(Color::Rgb { r: 0, g: 0, b: 0 });
                let mid_color = ansi::lerp_color(original_bg, blink_col, 0.5);

                let total_ms = self.blink_duration.as_millis() as f32;
                let p1 = Duration::from_millis((total_ms * 0.25) as u64);
                let p2 = Duration::from_millis((total_ms * 0.45) as u64);
                let p3 = Duration::from_millis((total_ms * 0.30) as u64);

                let mut render_blink_phase = |this: &mut Self, color: Color| {
                    this.bg_color = Some(color);
                    this.invalidate_border_cache();

                    let lines = this.render_frame_with_viewport(
                        term_cols as usize,
                        Some(term_rows as usize),
                        false,
                    );

                    let _ = Self::prepare_viewport(&mut stdout, prev_height, lines.len());
                    let _ = Self::clear_previous_frame(&mut stdout, prev_height);
                    let _ = Self::print_lines_dynamic(&mut stdout, &lines);
                    prev_height = lines.len();
                };

                render_blink_phase(&mut self, mid_color);
                time::sleep(p1).await;

                render_blink_phase(&mut self, blink_col);
                time::sleep(p2).await;

                render_blink_phase(&mut self, mid_color);
                time::sleep(p3).await;

                self.bg_color = Some(original_bg);
                self.invalidate_border_cache();
            }

            // removing height restriction for the final frame
            self.max_height = None;

            // rendering full text without truncation
            let lines = self.render_frame_with_viewport(term_cols as usize, None, true);

            // The final frame is printed into the normal terminal flow, so it may be taller than
            // the screen: no cursor gymnastics (`prepare_viewport` cannot move above the screen top),
            // just wipe the live frame and let the terminal scroll.
            Self::clear_previous_frame(&mut stdout, prev_height)?;
            Self::print_lines_final(&mut stdout, &lines)?;
            lines
        } else {
            Self::clear_previous_frame(&mut stdout, prev_height)?;
            Vec::new()
        };

        // `None` = cancelled with `Esc`
        let output = if self.cancelled {
            None
        } else {
            Some(self.inner.extract_output())
        };

        Ok((output, final_lines))
    }
}

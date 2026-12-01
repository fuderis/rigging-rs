use crossterm::event::KeyEvent;
use std::sync::Arc;

/// How the [`Block`](super::Block) positions the scroll window when the content grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollMode {
    /// The window starts at the top of the content (default).
    #[default]
    Top,
    /// The window follows the end of the content (logs, streams) until the user scrolls up;
    /// reaching the bottom again (`End`) resumes following.
    FollowTail,
}

/// A trait for interactive terminal widgets using a reactive, snapshot-based model.
///
/// # Architecture & Key Principles
///
/// ### 1. State Isolation & Unidirectional Data Flow
///
/// The widget **never mutates** `State`. Application state is fully owned by the caller/framework.
/// During `render_frame`, the widget receives read-only snapshots (`Arc<Self::State>`).
///
/// * **Why:** Prevents lock contention and deadlocks during rendering loops.
/// * **Data Change Tracking:** The rendering engine tracks `State` updates externally.
///   Custom event handlers block the rendering loop during execution, so state changes
///   are naturally observed by the host engine without widget involvement.
///
/// ### 2. Widget-Local Lifecycle (`is_changed` & `is_finished`)
///
/// The `is_changed` and `is_finished` methods signal the **internal operational status of the widget itself**,
/// independent of user state:
///
/// * `is_changed()`: Returns `true` only if internal widget mechanics (e.g., local animations, cursor blinking)
///   require a repaint. If the widget relies purely on user state, returning `false` is optimal.
/// * `is_finished()`: Signals completion of internal processing. If no background widget logic is running,
///   it safely defaults to `true`.
///
/// ### 3. Non-Destructive Output Extraction
///
/// `extract_output(&mut self)` takes `&mut self` instead of consuming `self`.
///
/// * **Why:** Allows the widget instance to remain active in memory (e.g., rendered statically in terminal history)
///   while still returning its final result to the host application.
///
/// ### 4. Division of Responsibilities: the widget draws, the `Block` does the rest
///
/// A widget only turns its state into lines of text. Everything low-level belongs to [`Block`](super::Block):
///
/// * **Frame**: borders, titles, padding, margins, background, blink and width/height constraints.
/// * **Scrolling**: when the content is taller than the terminal the `Block` shows a window of it,
///   draws the scrollbar (`Block::scrollbar_color`) and handles `↑`/`↓`/`PageUp`/`PageDown`/`Home`/`End`
///   (plus `j`/`k`/`g`/`G`). The widget always returns **all** of its lines and never thinks about height.
/// * **Cancellation**: `Esc` ends the widget and `Block::render` returns `None`; `Ctrl+C` restores the terminal
///   and exits (or calls `Block::on_exit`).
/// * **Terminal**: raw mode, cursor, redraws, resize, final output into the terminal history.
///
/// Optional hints let a widget tune the scrolling without implementing it:
/// [`pinned_rows`](Widget::pinned_rows), [`focus_rows`](Widget::focus_rows),
/// [`scroll_mode`](Widget::scroll_mode) and [`uses_navigation_keys`](Widget::uses_navigation_keys).
///
/// `Block::render` returns `Option<Self::Output>`: `Some(output)` on completion, `None` if cancelled.
pub trait Widget {
    /// External state type owned by the application (read-only snapshot source).
    type State: Default + Clone + Sync + Send + 'static;

    /// The result type emitted when the widget completes its lifecycle.
    ///
    /// `Block::render` wraps it into `Option`: `None` means the user cancelled the widget.
    type Output;

    /// Internal event type dispatched via `Context::send_event`.
    type Event: Send + 'static;

    /// Indicates whether *internal widget-local state* changed and requires a redraw.
    ///
    /// User `State` updates are tracked externally by the renderer, so widgets without
    /// internal visual logic (e.g., animations) should return `false`.
    fn is_changed(&self) -> bool {
        false
    }

    /// Indicates whether the internal processing of the widget is complete.
    ///
    /// Custom handlers run synchronously before frame evaluation, so widgets without
    /// complex background logic can safely return `true`.
    fn is_finished(&self) -> bool {
        true
    }

    /// Renders **all** lines of the widget using the latest immutable snapshot of `State`.
    ///
    /// The widget does not care about the terminal height: if the content does not fit,
    /// the `Block` scrolls it (see the module docs).
    ///
    /// # Arguments
    /// * `state` - Read-only snapshot of the shared state.
    /// * `max_width` - Optional horizontal bounding constraint (already reduced by borders, padding
    ///   and, when needed, by the scrollbar column).
    /// * `is_final` - `true` if this is the final render pass before termination.
    fn render_frame(
        &mut self,
        state: &Arc<Self::State>,
        max_width: Option<usize>,
        is_final: bool,
    ) -> Vec<String>;

    /// Handles raw keyboard input events from the terminal.
    ///
    /// `Esc` (cancel) and the scroll keys are consumed by the `Block` before they get here,
    /// see [`cancel_on_esc`](Self::cancel_on_esc) and [`uses_navigation_keys`](Self::uses_navigation_keys).
    fn handle_key(&mut self, _key: KeyEvent) {}

    /// Handles custom domain events emitted from background tasks or `Context`.
    fn handle_event(&mut self, _event: Self::Event) {}

    /// Responds to terminal or container resize notifications.
    fn on_resize(&mut self, _cols: u16, _rows: u16) {}

    /// Returns relative cursor coordinates `(column, row)` within the **full** content, if active.
    ///
    /// The `Block` keeps this row visible while scrolling and hides the cursor if it is scrolled out.
    fn cursor_position(&self) -> Option<(usize, usize)> {
        None
    }

    /// Extracts the execution result without consuming `self`.
    ///
    /// Allows the widget instance to persist in memory (e.g., inside terminal history)
    /// while yielding its output to the engine.
    fn extract_output(&mut self) -> Self::Output;

    // ---- optional hints for the Block (all have sensible defaults) ----

    /// Number of rows `(top, bottom)` that must stay on screen while the rest scrolls
    /// (for example the prompt of a menu or the key hint of a dialog).
    ///
    /// Queried right after [`render_frame`](Self::render_frame). The `Block` shrinks the pinned areas
    /// when the window is too small to leave room for scrolling.
    fn pinned_rows(&self) -> (usize, usize) {
        (0, 0)
    }

    /// Rows `start..end` of the content that must be visible (the selected item, for example).
    ///
    /// Queried right after [`render_frame`](Self::render_frame). By default the row of
    /// [`cursor_position`](Self::cursor_position) is kept visible.
    fn focus_rows(&self) -> Option<(usize, usize)> {
        None
    }

    /// How the scroll window follows growing content.
    fn scroll_mode(&self) -> ScrollMode {
        ScrollMode::Top
    }

    /// Return `true` if the widget uses `↑ ↓ PageUp PageDown Home End` itself (menus, text fields).
    /// The `Block` then leaves these keys to the widget and scrolls to the [`focus_rows`](Self::focus_rows).
    /// Otherwise the `Block` scrolls the window with them (also with `j` `k` `g` `G`).
    fn uses_navigation_keys(&self) -> bool {
        false
    }

    /// Whether `Esc` cancels the widget by default (`Block::render` then returns `None`).
    ///
    /// Interactive widgets keep the default `true`; passive ones (progress, streams, static output)
    /// return `false` and can opt in with `Block::cancellable(true)`.
    fn cancel_on_esc(&self) -> bool {
        true
    }

    /// Notifies the widget about the number of rows of the scrollable area during the last frame
    /// (the whole content height if everything fits). Useful for page-wise navigation.
    fn on_viewport(&mut self, _view_rows: usize) {}
}

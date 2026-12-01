use crate::{
    render::{block::Block, widget::Widget},
    utils::ansi,
};
use serde::{Deserialize, Serialize};

#[cfg(feature = "markdown")]
use crossterm::style::Color;
use crossterm::{
    event::{KeyCode, KeyEvent, KeyModifiers},
    style::Stylize,
};
use std::sync::Arc;

#[cfg(feature = "highlight")]
use crate::theme::CodeTheme;
#[cfg(feature = "markdown")]
use crate::{
    render::markdown::Markdown,
    style::{BulletStyle, StripeStyle},
};

/// Confirmation answer.
///
/// # Examples
///
/// ```
/// use rigging::widgets::Confirm;
///
/// assert!(Confirm::Yes.confirmed());
/// assert!(Confirm::Always.confirmed());
/// assert!(!Confirm::No.confirmed());
/// ```
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Confirm {
    Yes,
    No,
    Always,
}

impl Confirm {
    /// Returns true if confirmed (`Yes` | `Always`).
    pub fn confirmed(&self) -> bool {
        matches!(self, Self::Yes | Self::Always)
    }
}

/// Confirmation prompt widget.
///
/// Returns `Some(`[`Confirm`]`)` on `y` / `n` / `a` (or `Enter` when a default is set)
/// and `None` if the user pressed `Esc`.
///
/// The widget only renders the prompt: when it does not fit the terminal the `Block` scrolls it
/// (`↑`/`↓`, `j`/`k`, `PageUp`/`PageDown`, `Home`/`End`) and draws the scrollbar. A multi-line prompt
/// puts the `[y/n]` hint on its own line, which stays pinned to the bottom while scrolling.
///
/// # Examples
///
/// ```no_run
/// use rigging::widgets::{Confirm, ConfirmPrompt};
///
/// # async fn demo() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
/// match ConfirmPrompt::new("Install the package?")
///     .default(Confirm::Yes)
///     .render()
///     .await?
/// {
///     Some(answer) if answer.confirmed() => println!("installing"),
///     Some(_) => println!("declined"),
///     None => println!("cancelled with Esc"),
/// }
/// # Ok(())
/// # }
/// ```
pub struct ConfirmPrompt {
    prompt: String,
    default: Option<Confirm>,
    output: Option<Confirm>,
    is_finished: bool,
    dirty: bool,
    /// The hint of the last frame is a separate line that has to stay pinned.
    hint_pinned: bool,

    #[cfg(feature = "markdown")]
    pub(crate) markdown: Option<Markdown>,
}

impl ConfirmPrompt {
    pub fn new(prompt: impl Into<String>) -> Block<Self> {
        Block::new(
            Self {
                prompt: prompt.into(),
                default: None,
                output: None,
                is_finished: false,
                dirty: true,
                hint_pinned: false,

                #[cfg(feature = "markdown")]
                markdown: Some(Markdown::default()),
            },
            (),
        )
    }

    /// Renders the prompt body (without the hint) for the given width.
    fn prompt_lines(&self, width: Option<usize>) -> Vec<String> {
        #[cfg(feature = "markdown")]
        {
            if let Some(md) = &self.markdown {
                let w = width.map_or(usize::MAX, |w| w.max(1));
                let rendered = md.render(&self.prompt, w);
                return rendered
                    .trim_end_matches(|c| c == '\r' || c == '\n')
                    .lines()
                    .map(str::to_owned)
                    .collect();
            }
        }

        match width {
            Some(w) if w > 0 => ansi::wrap_terminal_text(&self.prompt, w),
            _ => self.prompt.lines().map(str::to_owned).collect(),
        }
    }

    /// Puts the hint after the last prompt line, or on its own line if it does not fit.
    fn attach_hint(mut lines: Vec<String>, hint: &str, width: Option<usize>) -> Vec<String> {
        let hint_w = ansi::visible_width(hint);
        let fits = lines
            .last()
            .map(|last| width.map_or(true, |w| ansi::visible_width(last) + 1 + hint_w <= w));

        match fits {
            Some(true) => {
                if let Some(last) = lines.last_mut() {
                    last.push(' ');
                    last.push_str(hint);
                }
            }
            _ => lines.push(hint.to_string()),
        }
        lines
    }
}

impl Block<ConfirmPrompt> {
    /// Sets the answer used when the user presses `Enter`.
    pub fn default(mut self, default: Confirm) -> Self {
        self.inner.default = Some(default);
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

impl Widget for ConfirmPrompt {
    type State = ();
    type Output = Confirm;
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

        let hint_str = match self.default {
            Some(Confirm::Yes | Confirm::Always) => "[Y/n]",
            Some(Confirm::No) => "[y/N]",
            None => "[y/n]",
        };
        let hint = hint_str.dim().to_string();

        let body = self.prompt_lines(max_width);

        // a one-line prompt keeps the hint next to the question; a longer one gets
        // a separate hint line that the Block keeps pinned while the body scrolls
        if body.len() <= 1 {
            self.hint_pinned = false;
            return Self::attach_hint(body, &hint, max_width);
        }

        self.hint_pinned = true;
        let mut lines = body;
        lines.push(hint);
        lines
    }

    fn pinned_rows(&self) -> (usize, usize) {
        (0, usize::from(self.hint_pinned))
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if self.is_finished {
            return;
        }

        let is_ctrl_j =
            key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('j');

        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => self.answer(Confirm::Yes),
            KeyCode::Char('n') | KeyCode::Char('N') => self.answer(Confirm::No),
            KeyCode::Char('a') | KeyCode::Char('A') => self.answer(Confirm::Always),
            KeyCode::Enter => {
                if let Some(default) = self.default {
                    self.answer(default);
                }
            }
            _ if is_ctrl_j => {
                if let Some(default) = self.default {
                    self.answer(default);
                }
            }
            _ => {}
        }
    }

    fn extract_output(&mut self) -> Self::Output {
        self.output
            .take()
            .or(self.default)
            .unwrap_or(Confirm::No)
    }
}

impl ConfirmPrompt {
    fn answer(&mut self, answer: Confirm) {
        self.output = Some(answer);
        self.is_finished = true;
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ansi;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn strip(s: &str) -> String {
        strip_ansi_escapes::strip_str(s)
    }

    fn frame(block: &mut Block<ConfirmPrompt>, width: usize, rows: Option<usize>) -> Vec<String> {
        block.render_frame_with_viewport(width, rows, false)
    }

    fn long_prompt(lines: usize) -> String {
        (1..=lines)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    #[test]
    fn answers_map_to_variants() {
        for (code, expected) in [
            (KeyCode::Char('y'), Confirm::Yes),
            (KeyCode::Char('N'), Confirm::No),
            (KeyCode::Char('a'), Confirm::Always),
        ] {
            let mut block = ConfirmPrompt::new("Proceed?");
            block.process_key(key(code));
            assert!(block.inner.is_finished());
            assert!(!block.is_cancelled());
            assert_eq!(block.inner.extract_output(), expected);
        }
    }

    #[test]
    fn enter_uses_default_only_if_set() {
        let mut block = ConfirmPrompt::new("Proceed?");
        block.process_key(key(KeyCode::Enter));
        assert!(!block.inner.is_finished());

        let mut block = ConfirmPrompt::new("Proceed?").default(Confirm::No);
        block.process_key(key(KeyCode::Enter));
        assert!(block.inner.is_finished());
        assert_eq!(block.inner.extract_output(), Confirm::No);
    }

    #[test]
    fn esc_is_handled_by_the_block() {
        let mut block = ConfirmPrompt::new("Proceed?").default(Confirm::Yes);
        assert!(block.process_key(key(KeyCode::Esc)));

        assert!(block.is_cancelled());
        // the widget itself never saw the key
        assert!(!block.inner.is_finished());
    }

    #[test]
    fn short_prompt_keeps_hint_on_the_same_line() {
        let mut block = ConfirmPrompt::new("Proceed?").default(Confirm::Yes);
        let lines = frame(&mut block, 40, Some(10));
        assert_eq!(lines.len(), 1);
        assert!(strip(&lines[0]).contains("Proceed? [Y/n]"));
    }

    #[test]
    fn long_prompt_scrolls_with_the_hint_pinned() {
        let mut block = ConfirmPrompt::new(long_prompt(50)).default(Confirm::No);
        let lines = frame(&mut block, 40, Some(8));

        assert_eq!(lines.len(), 8, "frame must not exceed the window");
        for l in &lines {
            assert!(ansi::visible_width(l) <= 40);
        }
        assert!(strip(lines.last().unwrap()).contains("[y/N]"));
        assert!(lines.iter().any(|l| l.contains('┃')), "scrollbar expected");
    }

    #[test]
    fn block_scrolls_the_prompt_with_keys() {
        let mut block = ConfirmPrompt::new(long_prompt(50));
        let first = frame(&mut block, 40, Some(8));

        assert!(block.process_key(key(KeyCode::PageDown)));
        let second = frame(&mut block, 40, Some(8));
        assert_ne!(first[0], second[0]);

        assert!(block.process_key(key(KeyCode::End)));
        let last = frame(&mut block, 40, Some(8));
        assert!(strip(&last[last.len() - 2]).contains("line 50"));
        assert!(strip(last.last().unwrap()).contains("[y/n]"));

        // already at the end
        assert!(!block.process_key(key(KeyCode::Down)));

        assert!(block.process_key(key(KeyCode::Home)));
        assert_eq!(frame(&mut block, 40, Some(8)), first);
    }

    #[test]
    fn vim_keys_scroll_and_never_confirm() {
        let mut block = ConfirmPrompt::new(long_prompt(50));
        let _ = frame(&mut block, 40, Some(8));
        for code in [KeyCode::Char('j'), KeyCode::Char('k'), KeyCode::Char('G')] {
            block.process_key(key(code));
        }
        assert!(!block.inner.is_finished());
    }

    #[test]
    fn final_render_prints_everything() {
        let mut block = ConfirmPrompt::new(long_prompt(50));
        let lines = block.render_frame_with_viewport(40, None, true);
        assert!(lines.len() >= 50);
    }

    #[test]
    fn long_unwrapped_line_never_exceeds_width() {
        let mut block = ConfirmPrompt::new("x".repeat(500)).default(Confirm::Yes);
        for l in &frame(&mut block, 30, Some(20)) {
            assert!(ansi::visible_width(l) <= 29, "line too wide: {l:?}");
        }
    }
}

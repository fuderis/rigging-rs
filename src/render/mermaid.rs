use crate::utils::ansi;

use merman::{
    AsciiRequest, OperationControl, RenderOutput, RenderRequest, Renderer,
    ascii::{AsciiCharset, AsciiRenderOptions, AsciiViewportPolicy},
};

/// Terminal Mermaid diagram renderer backed by `merman`.
#[derive(Clone, Debug)]
pub struct Mermaid {
    /// Fallback target width in terminal display cells when `max_width == 0`.
    pub max_width: usize,
    /// Render pure ASCII box drawing instead of Unicode box-drawing glyphs.
    pub ascii_only: bool,
}

impl Default for Mermaid {
    fn default() -> Self {
        Self {
            max_width: 80,
            ascii_only: false,
        }
    }
}

impl Mermaid {
    /// Creates a new [`Mermaid`] renderer with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets fallback target width in terminal display cells.
    pub fn max_width(mut self, max_width: usize) -> Self {
        self.max_width = max_width;
        self
    }

    /// Switches between Unicode (`false`) and ASCII (`true`) box drawing.
    pub fn ascii_only(mut self, ascii_only: bool) -> Self {
        self.ascii_only = ascii_only;
        self
    }

    /// Renders Mermaid source into a terminal block fitting within `max_width`.
    /// Returns `None` if empty, invalid/unsupported, or wider than `max_width`.
    pub fn generate(&self, raw: &str, max_width: usize) -> Option<String> {
        let effective_width = if max_width == 0 {
            self.max_width
        } else {
            max_width
        };
        if effective_width == 0 {
            return None;
        }

        let source = raw.trim();
        if source.is_empty() {
            return None;
        }

        #[cfg(feature = "mermaid")]
        let rendered = self.render_merman(source, effective_width)?;

        #[cfg(not(feature = "mermaid"))]
        let rendered = {
            let _ = (source, effective_width);
            return None;
        };

        let normalized = rendered.replace("\r\n", "\n").replace('\r', "\n");
        let trimmed_end = normalized.trim_end_matches('\n');
        if trimmed_end.is_empty() {
            return None;
        }

        // Guard inline layout: if any line exceeds target width, fall back to code block.
        let fits = trimmed_end
            .split('\n')
            .all(|line| ansi::visible_width(line) <= effective_width);
        if !fits {
            return None;
        }

        Some(format!("{trimmed_end}\n"))
    }

    fn render_merman(&self, source: &str, width: usize) -> Option<String> {
        let charset = if self.ascii_only {
            AsciiCharset::Ascii
        } else {
            AsciiCharset::Unicode
        };

        let mut options = AsciiRenderOptions::default();
        options.charset = charset; // if `charset` is private in your version, set via its `with_*` / setter method

        let viewport = AsciiViewportPolicy::default();
        let _ = (viewport, width); // set max width / columns if your `AsciiViewportPolicy` exposes width/cols

        let request = AsciiRequest {
            options,
            resources: Default::default(),
            viewport,
            native_theme: None,
        };

        let output = Renderer::new()
            .render(RenderRequest::ascii(
                source,
                OperationControl::new(),
                request,
            ))
            .ok()?;

        match output {
            RenderOutput::Ascii(Some(ascii)) => Some(ascii.as_text().to_string()),
            _ => None,
        }
    }
}

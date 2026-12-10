use crossterm::style::{Color, Stylize};
use markdown::{ParseOptions, mdast::Node, to_mdast};
use qrcode::{Color as QrColor, QrCode as RawQrCode};

/// Terminal QR-code renderer.
#[derive(Clone, Debug)]
pub struct QrCode {
    /// Quiet-zone margin in QR modules around the matrix.
    pub quiet: usize,
    /// Color of dark QR modules.
    pub qrcode_color: Option<Color>,
    /// Color of light QR modules and quiet-zone background.
    pub qrcode_background: Option<Color>,
}

impl Default for QrCode {
    fn default() -> Self {
        Self {
            quiet: 2,
            qrcode_color: None,
            qrcode_background: None,
        }
    }
}

impl QrCode {
    /// Creates a new [`QrCode`] renderer with default quiet-zone margin and colors.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the quiet-zone margin in modules.
    pub fn quiet(mut self, quiet: usize) -> Self {
        self.quiet = quiet;
        self
    }

    /// Sets the color of dark QR modules.
    pub fn qrcode_color(mut self, color: Color) -> Self {
        self.qrcode_color = Some(color);
        self
    }

    /// Sets the color of light QR modules and quiet-zone background.
    pub fn qrcode_background(mut self, color: Color) -> Self {
        self.qrcode_background = Some(color);
        self
    }

    /// Extracts payload from raw block content and renders an ANSI half-block QR string
    /// if it fits within `max_width`. Returns `None` if empty, invalid, or wider than `max_width`.
    pub fn generate(&self, raw: &str, max_width: usize) -> Option<String> {
        if max_width == 0 {
            return None;
        }

        let payload = extract_qrcode_payload(raw);
        if payload.is_empty() {
            return None;
        }

        let qr = RawQrCode::new(payload.as_bytes()).ok()?;
        let matrix = qr.to_colors();
        let width = qr.width();
        let quiet = self.quiet;
        let total_cols = width.checked_add(quiet.checked_mul(2)?)?;

        if total_cols > max_width {
            return None;
        }

        let is_dark = |x: isize, y: isize| -> bool {
            if x < 0 || y < 0 || x >= width as isize || y >= width as isize {
                return false;
            }
            matches!(matrix[y as usize * width + x as usize], QrColor::Dark)
        };

        let start_y = -(quiet as isize);
        let end_y = (width + quiet) as isize;
        let start_x = -(quiet as isize);
        let end_x = (width + quiet) as isize;

        let estimated_rows = ((end_y - start_y) as usize).div_ceil(2);
        let mut lines = Vec::with_capacity(estimated_rows);

        let dark_col = self.qrcode_color.unwrap_or(Color::Black);
        let light_col = self.qrcode_background.unwrap_or(Color::White);

        let mut y = start_y;
        while y < end_y {
            let mut row = String::with_capacity(total_cols * 4);
            let mut x = start_x;
            while x < end_x {
                let top = is_dark(x, y);
                let bot = if y + 1 < end_y {
                    is_dark(x, y + 1)
                } else {
                    false
                };

                // Top half-block uses foreground (`dark_col` when dark, `light_col` when light),
                // bottom half-block uses background (`dark_col` when dark, `light_col` when light).
                let top_c = if top { dark_col } else { light_col };
                let bot_c = if bot { dark_col } else { light_col };
                row.push_str(&"▀".with(top_c).on(bot_c).to_string());
                x += 1;
            }

            lines.push(row);
            y += 2;
        }

        Some(lines.join("\n") + "\n")
    }
}

fn extract_qrcode_payload(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let Ok(ast) = to_mdast(trimmed, &ParseOptions::gfm()) else {
        return trimmed.to_string();
    };

    if let Some(url) = find_first_link_url(&ast) {
        let url = url.trim();
        if !url.is_empty() {
            return url.to_string();
        }
    }

    let plain = collect_plain_text(&ast);
    let plain_trimmed = plain.trim();
    if plain_trimmed.is_empty() {
        trimmed.to_string()
    } else {
        plain_trimmed.to_string()
    }
}

fn find_first_link_url(node: &Node) -> Option<&str> {
    match node {
        Node::Link(link) => Some(link.url.as_str()),
        _ => {
            for child in node.children().into_iter().flatten() {
                if let Some(found) = find_first_link_url(child) {
                    return Some(found);
                }
            }
            None
        }
    }
}

fn collect_plain_text(node: &Node) -> String {
    match node {
        Node::Text(t) => t.value.clone(),
        Node::InlineCode(c) => c.value.clone(),
        Node::Code(c) => c.value.clone(),
        _ => node
            .children()
            .into_iter()
            .flatten()
            .map(collect_plain_text)
            .collect(),
    }
}

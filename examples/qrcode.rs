//! QR code block demo in an inline `Text` widget.
//!
//! Run with:
//! `cargo run --example qrcode_demo --features "widgets qrcode"`

use rigging::{
    style::{Align, BorderStyle},
    widgets::Text,
};

const QR_CODE_BLOCK: &str = "\
# Rigging TUI Framework

Scan the link below to open the repository:

```qrcode
[https://github.com/fuderis/rigging-rs.git](https://github.com/fuderis/rigging-rs.git)
```\
";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _ = Text::new("")
        .border_style(BorderStyle::Rounded)
        .title(" QR Code Preview ", Align::TopLeft)
        .qrcode_color(rigging::Color::DarkRed)
        .qrcode_background(rigging::Color::White)
        .handler(|mut ctx| async move {
            *ctx.state = QR_CODE_BLOCK.to_string();
            ctx.finish();
        })
        .render()
        .await?;

    Ok(())
}

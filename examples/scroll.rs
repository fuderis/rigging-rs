//! Scrolling demo: every widget copes with content taller than the terminal.
//!
//! Shrink your terminal to ~12 rows and run:
//! `cargo run --example scroll --features widgets`
//!
//! * `Confirm` - a huge description: `↑`/`↓`, `PageUp`/`PageDown`, `Home`/`End`.
//! * `Select`  - 200 items: the selection always stays visible.
//! * `Input`   - multi-line text taller than the screen (`Alt+Enter` submits).
//! * `Text`    - a long stream follows its tail; scroll back with `PageUp`, `End` resumes.
//!
//! `Esc` cancels any of them and the widget returns `None`.

use std::time::Duration;

use rigging::{
    style::{Align, BorderStyle, Padding},
    widgets::{Confirm, ConfirmPrompt, Input, SelectMenu, Text},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 1. Confirm with a very long description
    let description = (1..=80)
        .map(|i| format!("Step {i}: modify configuration file number {i}"))
        .collect::<Vec<_>>()
        .join("\n\n");

    let answer = ConfirmPrompt::new(format!("Apply these changes?\n\n{description}"))
        .default(Confirm::No)
        .border_style(BorderStyle::Rounded)
        .title(" Review ", Align::TopLeft)
        .render()
        .await?;
    println!("confirm  -> {answer:?}");

    // 2. Select with more items than rows
    let items: Vec<String> = (1..=200).map(|i| format!("Option #{i}")).collect();
    let picked = SelectMenu::new("Pick an option:", items)
        .border_style(BorderStyle::Single)
        .render()
        .await?;
    println!("select   -> {picked:?}");

    // 3. Multi-line input
    let text = Input::new()
        .multiline(true)
        .placeholder("Type a lot of lines (Alt+Enter to submit, Esc to cancel)")
        .border_style(BorderStyle::Rounded)
        .padding(Padding::hor(1))
        .show_cursor(true)
        .render()
        .await?;
    println!("input    -> {:?}", text.as_deref().map(str::len));

    // 4. A long stream
    let done = Text::new("Streaming (Esc to stop, PageUp to scroll back)")
        .cancellable(true)
        .border_style(BorderStyle::Rounded)
        .handler(|mut ctx| async move {
            let mut body = String::new();
            for i in 1..=300 {
                if ctx.is_cancelled() {
                    return;
                }
                body.push_str(&format!("log line {i}\n\n"));
                *ctx.state = body.clone();
                ctx.notify();
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            ctx.finish();
        })
        .render()
        .await?;
    println!("text     -> {done:?}");

    Ok(())
}

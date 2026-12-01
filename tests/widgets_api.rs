//! Public-API checks for the widgets: output types and the `Confirm` enum.
#![cfg(feature = "widgets")]

use rigging::widgets::{Confirm, ConfirmPrompt, Input, Print, ProgressBar, SelectMenu, Text};

/// Compile-time proof that `Block::render` returns `Option<T>` for every widget
/// (`None` = cancelled with `Esc`).
#[allow(dead_code)]
async fn output_types() {
    let _: Option<Confirm> = ConfirmPrompt::new("?").render().await.unwrap();
    let _: Option<usize> = SelectMenu::new("?", vec!["a"]).render().await.unwrap();
    let _: Option<String> = Input::new().render().await.unwrap();
    let _: Option<()> = Text::new("x").render().await.unwrap();
    let _: Option<()> = ProgressBar::new(0, 1).render().await.unwrap();
    let _: Option<()> = Print::new().render().await.unwrap();
}

#[test]
fn confirm_semantics() {
    assert!(Confirm::Yes.confirmed());
    assert!(Confirm::Always.confirmed());
    assert!(!Confirm::No.confirmed());
}

//! Basic widget tour: confirm -> select -> progress bar.
//!
//! Every interactive widget returns `Option<T>`: `Esc` cancels and yields `None`.
//!
//! Run with: `cargo run --example test --features widgets`

use std::time::Duration;
use tokio::time::sleep;

use rigging::widgets::{Confirm, ConfirmPrompt, ProgressBar, SelectMenu};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let confirm_res: Option<Confirm> = ConfirmPrompt::new("Should I continue installing packages?")
        .default(Confirm::Yes)
        .render()
        .await?;

    match confirm_res {
        Some(Confirm::Yes) => println!("User agreed to the execution."),
        Some(Confirm::Always) => println!("User agreed and won't be asked again."),
        Some(Confirm::No) => {
            println!("User rejected the action.");
            return Ok(());
        }
        None => {
            println!("Action has been canceled (Esc).");
            return Ok(());
        }
    }

    let packages = vec!["Fast-Engine v2.1", "Core-Utils v0.9", "Full-Suite v3.0"];

    let Some(idx) = SelectMenu::new("Select the package to download:", packages.clone())
        .render()
        .await?
    else {
        println!("Selection is canceled (Esc).");
        return Ok(());
    };
    let selected_pkg = packages[idx];

    let finished = ProgressBar::new_with_label(0, 100, format!("Downloading {selected_pkg}..."))
        .cancellable(true)
        .handler(move |mut ctx| async move {
            for i in 1..=100 {
                if ctx.is_cancelled() {
                    return;
                }
                sleep(Duration::from_millis(20)).await;
                ctx.current = i;
                ctx.sync();
                ctx.notify();
            }
            ctx.current = 100;
            ctx.label.replace("Download is completed!".into());
            ctx.finish();
        })
        .max_width(80)
        .render()
        .await?;

    if finished.is_none() {
        println!("Download is canceled (Esc).");
    }

    Ok(())
}

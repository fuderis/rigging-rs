//! Complex Mermaid diagram block demo in an inline `Text` widget.
//!
//! Run with:
//! `cargo run --example mermaid_demo --features "widgets mermaid"`

use rigging::{
    style::{Align, BorderStyle},
    widgets::Text,
};

const MERMAID_BLOCK: &str = r#"
# Rigging Mermaid Pipeline

Complex flowchart with subgraphs, branching decisions, and labeled edges:

```mermaid
flowchart TD
    Prompt((User Prompt)) --> Context[Context Builder]
    Context --> Budget{Within Token Budget?}

    Budget -->|Trimmed| Router{Task & Cost}
    Budget -->|Ok| Router

    Router -->|Interactive| FastLLM[Cloud LLM / Stream]
    Router -->|Background| LocalLLM[Local Model Worker]
    Router -->|Tool / IPC| Agent[Domain Agent / Tool]

    FastLLM --> StreamOut((SSE / TUI Stream))
    LocalLLM --> Notes[Session Notes / Index]
    Agent --> Guard{Confirmed Action?}

    Guard -->|Approved| Exec[Run Script / IPC]
    Guard -->|Rejected| Skip[Skip / Ask User]

    Exec --> StreamOut
    Skip --> StreamOut
    Notes --> Context
```

```mermaid
xychart-beta
    title "Token Budget & Latency"
    x-axis ["T1", "T2", "T3", "T4", "T5"]
    y-axis "ms / 10" 0 --> 100
    bar [20, 45, 35, 80, 50]
    line [18, 40, 32, 70, 46]
```
"#;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _ = Text::new("")
        .border_style(BorderStyle::Rounded)
        .title(" Mermaid Diagram Preview ", Align::TopLeft)
        // .mermaid_color(rigging::Color::Red)
        .handler(|mut ctx| async move {
            *ctx.state = MERMAID_BLOCK.to_string();
            ctx.finish();
        })
        .render()
        .await?;

    Ok(())
}

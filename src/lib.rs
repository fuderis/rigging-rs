#![doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md"))]
mod error;
mod prelude;

pub use error::Error;

pub mod utils;

pub mod state;
pub use state::State;

#[cfg(feature = "parser")]
pub mod parser;
#[cfg(feature = "parser")]
pub use parser::{Commands, Context as CommandContext, PkgMeta};

#[cfg(feature = "render")]
pub mod render;
#[cfg(feature = "render")]
pub use render::Context as WidgetContext;

#[cfg(feature = "render")]
pub mod style;
#[cfg(feature = "render")]
pub use style::*;

#[cfg(feature = "widgets")]
pub mod widgets;

#[cfg(feature = "highlight")]
pub mod theme;

pub use crossterm::{
    self,
    style::{Color, Stylize},
};

//! How other programs reach DeepDive, and how DeepDive reaches OpenJarvis.
//!
//! The running app makes one [`Desk`] and gives it to [`hub::serve`] and [`api::start`]. The MCP server is a separate
//! small program that talks to the app through the hub, so there is only ever one DeepDive acting on the screen.

pub mod api;
mod desk;
pub mod hub;
pub mod jarvis;
pub mod mcp;
mod pipe;
mod text;
mod win;

pub use desk::{App, Bus, Desk};
use std::time::Duration;

/// Other programs give up after ten minutes (OpenJarvis does), so a run ends a little sooner, with an answer.
const RUN_LIMIT: Duration = Duration::from_secs(9 * 60);
/// Longest request text accepted from another program.
const REQUEST_MAX: usize = 4000;

#[cfg(test)]
#[path = "../tests/fake/mod.rs"]
mod fake;

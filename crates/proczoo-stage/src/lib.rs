//! `stage`: drawing the zoo into a palette framebuffer, and the demo story.
//!
//! Every stage (terminal, export, the chat widget's fixtures) draws through
//! here, so the zoo looks the same everywhere.

pub mod album;
pub mod card;
pub mod film;
pub mod stage;
pub mod story;
pub mod widget;

pub use stage::*;

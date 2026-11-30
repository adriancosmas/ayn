//! Shared domain model and sync rules for ayn.
//!
//! This crate must stay WASM-safe: no filesystem, no network, no wall-clock
//! reads. Callers pass the current time in where it is needed.

pub mod hlc;
#[cfg(feature = "html")]
pub mod linkmeta;
pub mod model;
pub mod prompt;
pub mod sync;

pub use hlc::{Clock, Hlc};
pub use model::{Bookmark, Item, Kind, Note, Prompt, Record, Snippet, SnippetFile};

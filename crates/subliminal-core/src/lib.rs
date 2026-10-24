//! Subliminal's editor core: documents, selections, commands, search and highlighting.
//! Nothing here depends on the GUI, so it can be tested and reused headlessly.

pub mod commands;
pub mod document;
pub mod fuzzy;
pub mod highlight;
pub mod history;
pub mod keymap;
pub mod lang;
pub mod search;
pub mod selection;
pub mod settings;

pub use document::{Document, Edit, LineEnding};
pub use history::EditKind;
pub use selection::{Selection, Selections};
pub use settings::Settings;
pub use syntect;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

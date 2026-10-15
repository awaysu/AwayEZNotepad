//! Local notes: storage, tree, file operations, search and file watching.
//! Nothing in this module talks to the network.

pub mod manager;
pub mod paths;
pub mod search;
pub mod storage;
pub mod watcher;

pub use manager::{NoteManager, TreeNode};
pub use paths::RelPath;

use std::sync::{Arc, Mutex};

/// Serialises local file mutations between the UI and the sync engine. The
/// engine holds it only for the short "check precondition + write" step,
/// never across network calls.
pub type FsLock = Arc<Mutex<()>>;

/// File name of the Todo note inside the Notes folder (same as the C# version).
pub const TODO_FILE_NAME: &str = "start.txt";
/// Default name suggested for new notes (same as the C# version).
pub const NEW_FILE_NAME: &str = "newfile";
/// Content of a freshly created Todo note.
pub const TODO_WELCOME: &str = "Welcome!";

//! AwayEZNotepad — a local-first notepad with optional Google Drive sync.
//!
//! Layering (see `docs/ARCHITECTURE.md`):
//! - [`notes`]: local note storage, tree, search, file watching (no network).
//! - [`sync`]: sync database, sync engine and the Google Drive client.
//! - [`backup`], [`legacy`]: ZIP backup/restore and import from the C# version.
//! - [`config`], [`i18n`]: settings and UI strings.
//! - [`ui`] + [`app`]: the egui front-end. The UI never performs network calls;
//!   it talks to the sync worker thread through channels.
//! - [`update`]: manual check for a newer version (About window).

pub mod app;
pub mod backup;
pub mod config;
pub mod i18n;
pub mod legacy;
pub mod notes;
pub mod sync;
pub mod ui;
pub mod update;
pub mod utils;

pub const APP_NAME: &str = "AwayEZNotepad";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

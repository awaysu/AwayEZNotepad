//! Sync status shared between the worker thread and the UI.

use super::database::ConflictRecord;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SyncState {
    /// Not signed in: a purely local notepad.
    #[default]
    LocalOnly,
    SigningIn,
    /// Signed in, no sync has completed yet in this session.
    Connected,
    Syncing,
    Synced,
    Offline,
    Paused,
    /// Synced, but there are unresolved conflicts.
    Conflict,
    AuthRequired,
    Error,
    /// A large deletion is waiting for the user's confirmation.
    NeedsConfirmation,
}

#[derive(Clone, Debug, Default)]
pub struct SyncStatus {
    pub state: SyncState,
    pub account: Option<String>,
    pub last_success: Option<String>,
    pub pending: usize,
    pub conflicts: Vec<ConflictRecord>,
    pub last_error: Option<String>,
    pub progress: Option<String>,
    pub mass_delete: Option<(usize, usize)>,
    /// (time, level, message), newest first.
    pub log: Vec<(String, String, String)>,
    pub oauth_configured: bool,
    pub keyring_available: bool,
    /// Bumped whenever the sync engine changed local files.
    pub local_generation: u64,
}

pub type SharedStatus = Arc<Mutex<SyncStatus>>;

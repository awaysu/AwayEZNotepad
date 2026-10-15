//! Google Drive REST API v3 + OAuth 2.0 (Authorization Code + PKCE).
//!
//! Only this module performs network I/O. Endpoints are configurable so the
//! test-suite can point everything at an in-process fake Drive server.

pub mod auth;
pub mod changes;
pub mod client;
pub mod files;
pub mod token_store;

pub use auth::{GoogleAuth, OAuthConfig};
pub use client::{DriveClient, DriveError, RetryPolicy};
pub use files::DriveFile;

pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
pub const ROOT_FOLDER_NAME: &str = "AwayEZNotepad";

/// appProperties keys written on every file we create.
pub mod props {
    /// Marks the app's root folder.
    pub const ROOT: &str = "awezRoot";
    /// Stable local uid of the item.
    pub const UID: &str = "awezUid";
    /// Device that last wrote the content (used in conflict names).
    pub const DEVICE: &str = "awezDevice";
}

/// Public Google endpoints.
pub const GOOGLE_API_BASE: &str = "https://www.googleapis.com";
pub const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";

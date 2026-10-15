//! Refresh-token storage in the OS credential store:
//! Windows Credential Manager, macOS Keychain, Secret Service on Linux.
//! Tokens are never written to config.toml or sync.db. If no credential
//! store is available the token is kept in memory only for this session.

const SERVICE: &str = "AwayEZNotepad";
const USER: &str = "google-oauth-refresh-token";

fn entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, USER).map_err(|e| e.to_string())
}

pub fn save_refresh_token(token: &str) -> Result<(), String> {
    entry()?.set_password(token).map_err(|e| e.to_string())
}

pub fn load_refresh_token() -> Option<String> {
    entry().ok()?.get_password().ok().filter(|t| !t.is_empty())
}

pub fn delete_refresh_token() -> Result<(), String> {
    match entry()?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Whether a secure credential store is usable on this machine.
pub fn store_available() -> bool {
    keyring::Entry::store_status().is_ok()
}

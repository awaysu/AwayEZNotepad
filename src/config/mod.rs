//! Settings (TOML) and platform data locations.
//!
//! Default layout (platform user-data directory, never next to the exe):
//! ```text
//! <data>/AwayEZNotepad/
//!   Notes/      notes (synced)          – can be relocated in Settings
//!   Backups/    ZIP backups (not synced)
//!   Internal/   sync.db, trash, lock    (never synced)
//! <config>/AwayEZNotepad/config.toml
//! ```

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Zh,
    En,
}

/// Colour scheme of the light theme (icons, labels, lists, buttons).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum ColorScheme {
    /// 淡藍色 — the original C# look.
    #[default]
    Blue = 0,
    /// 淡紅色
    Red = 1,
    /// 淡灰色
    Gray = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartupOpen {
    /// Open the Todo note on start (C# behaviour).
    #[default]
    Todo,
    /// Re-open the last note.
    LastNote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeleteProtection {
    /// Confirmation dialog (default).
    #[default]
    Confirm,
    /// Confirmation + type the item name.
    TypeName,
    /// No confirmation (still goes to the recycle bin).
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    /// Keep both versions; the other side is saved as a `_conflict_` copy.
    #[default]
    KeepBoth,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncSettings {
    /// Automatic sync (on start, after save, periodically).
    pub auto_sync: bool,
    pub interval_minutes: u32,
    pub paused: bool,
    /// Label used in conflict file names. Empty = OS name.
    pub device_name: String,
    pub conflict_policy: ConflictPolicy,
    /// Files bigger than this are not synced.
    pub max_file_mb: u32,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            auto_sync: true,
            interval_minutes: 5,
            paused: false,
            device_name: String::new(),
            conflict_policy: ConflictPolicy::KeepBoth,
            max_file_mb: 5,
        }
    }
}

impl SyncSettings {
    pub fn device_label(&self) -> String {
        if self.device_name.trim().is_empty() {
            crate::utils::default_device_name()
        } else {
            self.device_name.trim().to_string()
        }
    }
}

/// OAuth client configuration. A Desktop OAuth client's "secret" is not a
/// real secret (it ships inside every copy of the app) – Google documents
/// this; security comes from PKCE + loopback redirect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GoogleSettings {
    pub client_id: String,
    pub client_secret: String,
}

impl GoogleSettings {
    /// Settings value, falling back to the build-time values
    /// `AWEZ_GOOGLE_CLIENT_ID` / `AWEZ_GOOGLE_CLIENT_SECRET`, then runtime env.
    pub fn effective_client_id(&self) -> Option<String> {
        non_empty(&self.client_id)
            .or_else(|| option_env!("AWEZ_GOOGLE_CLIENT_ID").and_then(non_empty))
            .or_else(|| {
                std::env::var("AWEZ_GOOGLE_CLIENT_ID")
                    .ok()
                    .as_deref()
                    .and_then(non_empty)
            })
    }

    pub fn effective_client_secret(&self) -> Option<String> {
        non_empty(&self.client_secret)
            .or_else(|| option_env!("AWEZ_GOOGLE_CLIENT_SECRET").and_then(non_empty))
            .or_else(|| {
                std::env::var("AWEZ_GOOGLE_CLIENT_SECRET")
                    .ok()
                    .as_deref()
                    .and_then(non_empty)
            })
    }

    /// Always `drive.file`: the app only touches files it created itself.
    /// (An old `scope` key in config.toml is ignored.)
    pub fn effective_scope(&self) -> &'static str {
        "https://www.googleapis.com/auth/drive.file"
    }
}

fn non_empty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub theme: ThemeChoice,
    pub color_scheme: ColorScheme,
    pub font_size: f32,
    /// Font size of the note list on the left.
    pub tree_font_size: f32,
    pub word_wrap: bool,
    pub show_line_numbers: bool,
    /// Custom Notes folder; empty = default location.
    pub notes_dir: String,
    pub startup_open: StartupOpen,
    pub last_opened: String,
    pub search_history: Vec<String>,
    pub search_ignore_case: bool,
    pub show_search_panel: bool,
    pub left_panel_width: f32,
    pub right_panel_width: f32,
    pub delete_protection: DeleteProtection,
    pub use_os_trash: bool,
    pub sync: SyncSettings,
    pub google: GoogleSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::Zh,
            theme: ThemeChoice::System,
            color_scheme: ColorScheme::Blue,
            font_size: 18.0,
            tree_font_size: 17.0,
            word_wrap: false,
            show_line_numbers: true,
            notes_dir: String::new(),
            startup_open: StartupOpen::Todo,
            last_opened: String::new(),
            search_history: Vec::new(),
            search_ignore_case: true,
            show_search_panel: true,
            left_panel_width: 260.0,
            right_panel_width: 320.0,
            delete_protection: DeleteProtection::Confirm,
            use_os_trash: true,
            sync: SyncSettings::default(),
            google: GoogleSettings::default(),
        }
    }
}

pub const MAX_SEARCH_HISTORY: usize = 30;
pub const MIN_FONT: f32 = 8.0;
pub const MAX_FONT: f32 = 72.0;
pub const MIN_TREE_FONT: f32 = 10.0;
pub const MAX_TREE_FONT: f32 = 32.0;

impl Settings {
    pub fn load(path: &Path) -> Settings {
        match std::fs::read_to_string(path) {
            Ok(s) => match toml::from_str::<Settings>(&s) {
                Ok(mut cfg) => {
                    cfg.normalize();
                    cfg
                }
                Err(e) => {
                    log::warn!("config parse error, using defaults: {e}");
                    // Keep the broken file for the user to inspect.
                    let _ = std::fs::copy(path, path.with_extension("toml.bad"));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let s = toml::to_string_pretty(self).context("serialising settings")?;
        crate::notes::storage::atomic_write(path, s.as_bytes())
    }

    pub fn normalize(&mut self) {
        self.font_size = self.font_size.clamp(MIN_FONT, MAX_FONT);
        self.tree_font_size = self.tree_font_size.clamp(MIN_TREE_FONT, MAX_TREE_FONT);
        self.sync.interval_minutes = self.sync.interval_minutes.clamp(1, 24 * 60);
        self.sync.max_file_mb = self.sync.max_file_mb.clamp(1, 5);
        self.search_history.truncate(MAX_SEARCH_HISTORY);
    }

    /// Add a keyword at the top of the history (deduplicated).
    pub fn push_search_history(&mut self, keyword: &str) {
        if keyword.is_empty() {
            return;
        }
        self.search_history.retain(|k| k != keyword);
        self.search_history.insert(0, keyword.to_string());
        self.search_history.truncate(MAX_SEARCH_HISTORY);
    }
}

/// Resolved file system locations.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub config_file: PathBuf,
    pub data_root: PathBuf,
    pub notes_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub internal_dir: PathBuf,
}

impl AppPaths {
    /// Standard locations. `AWEZ_DATA_DIR` overrides the data root
    /// (useful for portable installs and tests).
    pub fn discover() -> Result<AppPaths> {
        let (config_dir, data_root) = if let Ok(d) = std::env::var("AWEZ_DATA_DIR") {
            let d = PathBuf::from(d);
            (d.clone(), d)
        } else {
            let base = directories::BaseDirs::new().context("cannot determine home directory")?;
            (
                base.config_dir().join(crate::APP_NAME),
                base.data_dir().join(crate::APP_NAME),
            )
        };
        Ok(Self::with_roots(config_dir.join("config.toml"), data_root))
    }

    pub fn with_roots(config_file: PathBuf, data_root: PathBuf) -> AppPaths {
        AppPaths {
            config_file,
            notes_dir: data_root.join("Notes"),
            backups_dir: data_root.join("Backups"),
            internal_dir: data_root.join("Internal"),
            data_root,
        }
    }

    /// Apply the custom Notes folder from settings.
    pub fn apply_settings(&mut self, s: &Settings) {
        self.notes_dir = if s.notes_dir.trim().is_empty() {
            self.data_root.join("Notes")
        } else {
            PathBuf::from(s.notes_dir.trim())
        };
    }

    pub fn sync_db(&self) -> PathBuf {
        self.internal_dir.join("sync.db")
    }

    pub fn app_trash(&self) -> PathBuf {
        self.internal_dir.join("Trash")
    }

    pub fn lock_file(&self) -> PathBuf {
        self.internal_dir.join("instance.lock")
    }

    pub fn log_file(&self) -> PathBuf {
        self.internal_dir.join("AwayEZNotepad.log")
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        for d in [&self.notes_dir, &self.backups_dir, &self.internal_dir] {
            std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
        }
        if let Some(p) = self.config_file.parent() {
            std::fs::create_dir_all(p)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        let mut s = Settings {
            language: Language::En,
            ..Default::default()
        };
        s.push_search_history("a");
        s.push_search_history("b");
        s.push_search_history("a");
        assert_eq!(s.search_history, vec!["a", "b"]);
        s.save(&p).unwrap();
        let loaded = Settings::load(&p);
        assert_eq!(loaded, s);
        // Unknown/missing keys fall back to defaults.
        std::fs::write(&p, "font_size = 500\n[sync]\ninterval_minutes = 0\n").unwrap();
        let l = Settings::load(&p);
        assert_eq!(l.font_size, MAX_FONT);
        assert_eq!(l.sync.interval_minutes, 1);
        assert!(l.sync.auto_sync);
    }

    #[test]
    fn scope_is_always_drive_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        // Old configs may still carry `scope = "drive"`.
        std::fs::write(&p, "[google]\nscope = \"drive\"\n").unwrap();
        let s = Settings::load(&p);
        assert_eq!(
            s.google.effective_scope(),
            "https://www.googleapis.com/auth/drive.file"
        );
    }
}

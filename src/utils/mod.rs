//! Small shared helpers: hashing, time formatting, platform helpers.

use md5::Md5;
use sha2::{Digest, Sha256};
use std::path::Path;

/// Content hashes of a file. `sha256` is the local identity of the content;
/// `md5` is what Google Drive reports as `md5Checksum`, so we keep both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentHash {
    pub sha256: String,
    pub md5: String,
    pub size: u64,
}

pub fn hash_bytes(bytes: &[u8]) -> ContentHash {
    ContentHash {
        sha256: hex::encode(Sha256::digest(bytes)),
        md5: hex::encode(Md5::digest(bytes)),
        size: bytes.len() as u64,
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Timestamp used in file names, e.g. `20261015_120000`.
pub fn file_timestamp() -> String {
    chrono::Local::now().format("%Y%m%d_%H%M%S").to_string()
}

/// Human readable local time from an RFC3339 string.
pub fn display_time(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|_| rfc3339.to_string())
}

/// Default device label used in conflict file names ("Windows", "macOS", "Linux").
pub fn default_device_name() -> String {
    match std::env::consts::OS {
        "windows" => "Windows".into(),
        "macos" => "macOS".into(),
        "linux" => "Linux".into(),
        other => other.to_string(),
    }
}

/// Open the platform file manager showing `path` (selecting it when possible).
pub fn reveal_in_file_manager(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        if path.is_file() {
            let arg = format!("/select,{}", path.display());
            std::process::Command::new("explorer").arg(arg).spawn()?;
            return Ok(());
        }
    }
    #[cfg(target_os = "macos")]
    {
        if path.exists() {
            std::process::Command::new("open")
                .arg("-R")
                .arg(path)
                .spawn()?;
            return Ok(());
        }
    }
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    open::that_detached(dir)
}

/// Format a byte count for display.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_known_values() {
        let h = hash_bytes(b"abc");
        assert_eq!(h.md5, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            h.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(h.size, 3);
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(10), "10 B");
        assert_eq!(human_size(2048), "2.0 KB");
    }
}

//! Low level file I/O: atomic writes, UTF-8 reading, binary detection and
//! the application trash.

use anyhow::{Context, Result, bail};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const TEMP_PREFIX: &str = ".awez-tmp-";
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// Write `bytes` to `path` atomically: write a temp file in the same
/// directory, fsync it, then rename over the destination. A crash leaves
/// either the old or the new content, never a truncated file.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .with_context(|| format!("no parent directory for {}", path.display()))?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{TEMP_PREFIX}{}", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.with_context(|| format!("writing {}", path.display()))?;
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Create a new file; fails if it already exists (never overwrites).
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

/// Decoded text document.
#[derive(Clone, Debug)]
pub struct TextFile {
    pub text: String,
    /// The file started with a UTF-8 BOM (the C# version wrote one).
    pub had_bom: bool,
    /// The bytes were not valid UTF-8 and were decoded lossily.
    pub lossy: bool,
    /// SHA-256 of the raw bytes on disk.
    pub sha256: String,
}

pub fn decode_text(bytes: &[u8]) -> TextFile {
    let sha256 = crate::utils::sha256_hex(bytes);
    let (had_bom, body) = match bytes.strip_prefix(UTF8_BOM) {
        Some(rest) => (true, rest),
        None => (false, bytes),
    };
    match std::str::from_utf8(body) {
        Ok(s) => TextFile {
            text: s.to_string(),
            had_bom,
            lossy: false,
            sha256,
        },
        Err(_) => TextFile {
            text: String::from_utf8_lossy(body).into_owned(),
            had_bom,
            lossy: true,
            sha256,
        },
    }
}

pub fn read_text(path: &Path) -> Result<TextFile> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(decode_text(&bytes))
}

/// Encode text for saving, preserving a BOM if the file had one.
pub fn encode_text(text: &str, with_bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if with_bom {
        out.extend_from_slice(UTF8_BOM);
    }
    out.extend_from_slice(text.as_bytes());
    out
}

/// Heuristic binary detection: a NUL byte in the first 8 KiB.
pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

/// Extensions we never treat as text (search skips them).
pub fn is_binary_extension(name: &str) -> bool {
    const BIN: [&str; 24] = [
        "zip", "7z", "rar", "gz", "tar", "png", "jpg", "jpeg", "gif", "bmp", "ico", "webp", "pdf",
        "exe", "dll", "so", "dylib", "bin", "db", "sqlite", "mp3", "mp4", "mov", "docx",
    ];
    let (_, ext) = super::paths::split_ext(name);
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    BIN.contains(&ext.as_str())
}

/// Move `path` (file or directory) into the app trash directory, keeping its
/// relative location under a timestamped folder. Returns the new location.
pub fn move_to_app_trash(trash_dir: &Path, rel: &super::RelPath, path: &Path) -> Result<PathBuf> {
    let stamp = crate::utils::file_timestamp();
    let mut dest = rel.to_fs(&trash_dir.join(&stamp));
    let mut n = 1;
    while dest.exists() {
        n += 1;
        dest = rel.to_fs(&trash_dir.join(format!("{stamp}_{n}")));
    }
    if let Some(p) = dest.parent() {
        fs::create_dir_all(p)?;
    }
    if fs::rename(path, &dest).is_err() {
        // Cross-device: copy then delete.
        if path.is_dir() {
            bail!("cannot move folder {} to trash", path.display());
        }
        fs::copy(path, &dest)?;
        fs::remove_file(path)?;
    }
    Ok(dest)
}

/// Delete a file or folder, preferring the OS recycle bin.
pub fn delete_to_trash(
    use_os_trash: bool,
    app_trash: &Path,
    rel: &super::RelPath,
    path: &Path,
) -> Result<()> {
    if use_os_trash && trash::delete(path).is_ok() {
        return Ok(());
    }
    move_to_app_trash(app_trash, rel, path)?;
    Ok(())
}

/// Remove stale temp files left behind by a crash during `atomic_write`.
pub fn cleanup_temp_files(root: &Path) {
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if entry.file_type().is_file()
            && entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub/a.txt");
        atomic_write(&p, b"one").unwrap();
        atomic_write(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        let leftovers: Vec<_> = fs::read_dir(dir.path().join("sub")).unwrap().collect();
        assert_eq!(leftovers.len(), 1);
    }

    #[test]
    fn write_new_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        write_new(&p, b"1").unwrap();
        assert!(write_new(&p, b"2").is_err());
        assert_eq!(fs::read(&p).unwrap(), b"1");
    }

    #[test]
    fn bom_and_lossy() {
        let t = decode_text(b"\xEF\xBB\xBFhello");
        assert!(t.had_bom && !t.lossy);
        assert_eq!(t.text, "hello");
        assert_eq!(encode_text("hello", true), b"\xEF\xBB\xBFhello");
        let bad = decode_text(&[0x61, 0xff, 0x62]);
        assert!(bad.lossy);
        assert!(looks_binary(b"a\0b"));
        assert!(!looks_binary("中文".as_bytes()));
    }
}

//! ZIP backup and restore of the Notes folder.
//!
//! Backups live in `Backups/` (never synced). Restore shows a preview first,
//! takes an automatic safety backup, rejects unsafe entries (absolute paths,
//! `..`, symlinks) and caps total size to defuse zip bombs.

use crate::notes::paths::{RelPath, is_ignored_name};
use crate::notes::storage;
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

const MAX_ENTRIES: usize = 200_000;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// Create `notes_YYYYMMDD_HHMMSS.zip` in `backups_dir`.
pub fn create_backup(notes_dir: &Path, backups_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(backups_dir)?;
    let stamp = crate::utils::file_timestamp();
    let mut dest = backups_dir.join(format!("notes_{stamp}.zip"));
    let mut n = 2;
    while dest.exists() {
        dest = backups_dir.join(format!("notes_{stamp}_{n}.zip"));
        n += 1;
    }
    let tmp = dest.with_extension("zip.partial");
    let result = write_zip(notes_dir, &tmp);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

fn write_zip(notes_dir: &Path, dest: &Path) -> Result<()> {
    let file = File::create(dest).with_context(|| format!("creating {}", dest.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let walker = walkdir::WalkDir::new(notes_dir)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !is_ignored_name(&e.file_name().to_string_lossy()));
    for entry in walker {
        let entry = entry?;
        if entry.depth() == 0 || entry.file_type().is_symlink() {
            continue;
        }
        let Some(rel) = RelPath::from_fs(notes_dir, entry.path()) else {
            continue;
        };
        if entry.file_type().is_dir() {
            zip.add_directory(format!("{}/", rel.as_str()), opts)?;
        } else if entry.file_type().is_file() {
            zip.start_file(rel.as_str(), opts)?;
            let mut f = File::open(entry.path())?;
            std::io::copy(&mut f, &mut zip)?;
        }
    }
    let mut f = zip.finish()?;
    f.flush()?;
    f.sync_all()?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreKind {
    New,
    Overwrite,
    Identical,
}

#[derive(Clone, Debug)]
pub struct RestoreItem {
    pub rel: RelPath,
    pub size: u64,
    pub kind: RestoreKind,
}

#[derive(Clone, Debug, Default)]
pub struct RestorePreview {
    pub zip_path: PathBuf,
    pub items: Vec<RestoreItem>,
    pub folders: Vec<RelPath>,
    /// Entries rejected as unsafe (path traversal, absolute, symlink…).
    pub rejected: Vec<String>,
    pub total_bytes: u64,
}

impl RestorePreview {
    pub fn count(&self, k: RestoreKind) -> usize {
        self.items.iter().filter(|i| i.kind == k).count()
    }
}

fn safe_rel(file: &zip::read::ZipFile<'_, File>) -> Option<RelPath> {
    if file.is_symlink() {
        return None;
    }
    let p = file.enclosed_name()?;
    let s = p.to_str()?;
    let rel = RelPath::parse(s)?;
    if rel.components().any(is_ignored_name) {
        return None;
    }
    Some(rel)
}

pub fn inspect_backup(zip_path: &Path, notes_dir: &Path) -> Result<RestorePreview> {
    let file = File::open(zip_path).with_context(|| format!("opening {}", zip_path.display()))?;
    let mut archive = zip::ZipArchive::new(file).context("not a valid ZIP file")?;
    if archive.len() > MAX_ENTRIES {
        bail!("backup has too many entries ({})", archive.len());
    }
    let mut preview = RestorePreview {
        zip_path: zip_path.to_path_buf(),
        ..Default::default()
    };
    for i in 0..archive.len() {
        let mut f = archive.by_index(i)?;
        let name = f.name().map(|n| n.to_string()).unwrap_or_default();
        let Some(rel) = safe_rel(&f) else {
            preview.rejected.push(name);
            continue;
        };
        if f.is_dir() {
            preview.folders.push(rel);
            continue;
        }
        if f.size() > MAX_ENTRY_BYTES {
            preview.rejected.push(format!("{name} (too large)"));
            continue;
        }
        preview.total_bytes += f.size();
        if preview.total_bytes > MAX_TOTAL_BYTES {
            bail!("backup is too large to restore");
        }
        let dest = rel.to_fs(notes_dir);
        let kind = if dest.is_file() {
            let mut bytes = Vec::with_capacity(f.size() as usize);
            (&mut f).take(MAX_ENTRY_BYTES).read_to_end(&mut bytes)?;
            if std::fs::read(&dest).map(|d| d == bytes).unwrap_or(false) {
                RestoreKind::Identical
            } else {
                RestoreKind::Overwrite
            }
        } else {
            RestoreKind::New
        };
        preview.items.push(RestoreItem {
            rel,
            size: f.size(),
            kind,
        });
    }
    Ok(preview)
}

#[derive(Clone, Debug, Default)]
pub struct RestoreReport {
    pub written: usize,
    pub skipped: usize,
    pub safety_backup: Option<PathBuf>,
}

/// Restore. When `overwrite` is false, existing files are kept. A safety
/// backup of the current notes is always created first.
pub fn restore_backup(
    preview: &RestorePreview,
    notes_dir: &Path,
    backups_dir: &Path,
    overwrite: bool,
) -> Result<RestoreReport> {
    let safety = create_backup(notes_dir, backups_dir).context("creating safety backup")?;
    let file = File::open(&preview.zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut report = RestoreReport {
        safety_backup: Some(safety),
        ..Default::default()
    };
    let wanted: std::collections::HashMap<String, RestoreKind> = preview
        .items
        .iter()
        .map(|i| (i.rel.as_str().to_string(), i.kind))
        .collect();
    for d in &preview.folders {
        std::fs::create_dir_all(d.to_fs(notes_dir))?;
    }
    for i in 0..archive.len() {
        let mut f = archive.by_index(i)?;
        let Some(rel) = safe_rel(&f) else { continue };
        let Some(kind) = wanted.get(rel.as_str()) else {
            continue;
        };
        if *kind == RestoreKind::Identical || (*kind == RestoreKind::Overwrite && !overwrite) {
            report.skipped += 1;
            continue;
        }
        let mut bytes = Vec::with_capacity(f.size() as usize);
        (&mut f).take(MAX_ENTRY_BYTES).read_to_end(&mut bytes)?;
        let dest = rel.to_fs(notes_dir);
        // Never write through a symlinked parent.
        if let Some(parent) = dest.parent()
            && parent.exists()
            && std::fs::symlink_metadata(parent)?.file_type().is_symlink()
        {
            report.skipped += 1;
            continue;
        }
        if *kind == RestoreKind::New && dest.exists() && !overwrite {
            report.skipped += 1;
            continue;
        }
        storage::atomic_write(&dest, &bytes)?;
        report.written += 1;
    }
    Ok(report)
}

/// Backup files, newest first.
pub fn list_backups(backups_dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(backups_dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v.reverse();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_and_restore_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let notes = d.path().join("Notes");
        let backups = d.path().join("Backups");
        std::fs::create_dir_all(notes.join("P/empty")).unwrap();
        std::fs::write(notes.join("a.txt"), "A").unwrap();
        std::fs::write(notes.join("P/b.txt"), "中文").unwrap();
        std::fs::write(notes.join(".DS_Store"), "x").unwrap();
        let zip = create_backup(&notes, &backups).unwrap();
        assert!(
            zip.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("notes_")
        );

        std::fs::write(notes.join("a.txt"), "changed").unwrap();
        std::fs::remove_file(notes.join("P/b.txt")).unwrap();
        let p = inspect_backup(&zip, &notes).unwrap();
        assert_eq!(p.count(RestoreKind::Overwrite), 1);
        assert_eq!(p.count(RestoreKind::New), 1);
        assert!(p.items.iter().all(|i| i.rel.as_str() != ".DS_Store"));

        let r = restore_backup(&p, &notes, &backups, false).unwrap();
        assert_eq!(r.written, 1);
        assert_eq!(
            std::fs::read_to_string(notes.join("a.txt")).unwrap(),
            "changed"
        );
        assert_eq!(
            std::fs::read_to_string(notes.join("P/b.txt")).unwrap(),
            "中文"
        );
        let r = restore_backup(&p, &notes, &backups, true).unwrap();
        assert_eq!(r.written, 2);
        assert_eq!(std::fs::read_to_string(notes.join("a.txt")).unwrap(), "A");
        assert!(notes.join("P/empty").is_dir());
        assert!(list_backups(&backups).len() >= 3);
    }

    #[test]
    fn rejects_path_traversal() {
        let d = tempfile::tempdir().unwrap();
        let zpath = d.path().join("evil.zip");
        {
            let mut z = zip::ZipWriter::new(File::create(&zpath).unwrap());
            let o = SimpleFileOptions::default();
            z.start_file("../escape.txt", o).unwrap();
            z.write_all(b"x").unwrap();
            z.start_file("/abs.txt", o).unwrap();
            z.write_all(b"x").unwrap();
            z.start_file("ok/fine.txt", o).unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        let notes = d.path().join("Notes");
        std::fs::create_dir_all(&notes).unwrap();
        let p = inspect_backup(&zpath, &notes).unwrap();
        // "../escape.txt" is rejected; an absolute name is confined to the
        // notes folder by `enclosed_name` (never written outside it).
        assert!(p.rejected.iter().any(|r| r.contains("escape")));
        assert!(p.items.iter().all(|i| !i.rel.as_str().contains("..")));
        restore_backup(&p, &notes, &d.path().join("B"), true).unwrap();
        assert!(!d.path().join("escape.txt").exists());
        assert!(!std::path::Path::new("/abs.txt").exists());
        assert!(notes.join("ok/fine.txt").exists());
    }
}

//! Snapshot of the local Notes folder with content hashes.
//!
//! Hashes are cached by (size, mtime) in `local_cache` so unchanged files are
//! not re-read on every sync pass. Identity is decided by content hash, never
//! by name or modification time alone.

use crate::notes::paths::{RelPath, is_ignored_name};
use crate::sync::database::CachedHash;
use crate::utils::hash_bytes;
use anyhow::{Result, bail};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct LocalItem {
    pub path: RelPath,
    pub is_dir: bool,
    pub size: u64,
    pub sha256: String,
    pub md5: String,
    /// Bigger than the sync limit: never uploaded, never treated as deleted.
    pub too_large: bool,
}

#[derive(Clone, Debug, Default)]
pub struct LocalSnapshot {
    /// Keyed by case-folded path.
    pub items: HashMap<String, LocalItem>,
    /// Paths skipped because another item has the same case-folded path.
    pub case_duplicates: Vec<RelPath>,
}

impl LocalSnapshot {
    pub fn get(&self, p: &RelPath) -> Option<&LocalItem> {
        self.items.get(&p.key())
    }
}

fn mtime_ns(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

/// Scan `root`. Returns the snapshot and the refreshed hash cache.
pub fn scan(
    root: &Path,
    cache: &HashMap<String, CachedHash>,
    max_bytes: u64,
) -> Result<(LocalSnapshot, Vec<(String, CachedHash)>)> {
    if !root.is_dir() {
        bail!("notes folder {} is missing", root.display());
    }
    let mut snap = LocalSnapshot::default();
    let mut new_cache = Vec::new();
    let walker = walkdir::WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !is_ignored_name(&e.file_name().to_string_lossy()));
    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                log::warn!("scan: {e}");
                continue;
            }
        };
        if entry.depth() == 0 || entry.file_type().is_symlink() {
            continue;
        }
        let Some(rel) = RelPath::from_fs(root, entry.path()) else {
            continue;
        };
        let key = rel.key();
        if snap.items.contains_key(&key) {
            snap.case_duplicates.push(rel);
            continue;
        }
        if entry.file_type().is_dir() {
            snap.items.insert(
                key,
                LocalItem {
                    path: rel,
                    is_dir: true,
                    size: 0,
                    sha256: String::new(),
                    md5: String::new(),
                    too_large: false,
                },
            );
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let size = meta.len();
        let mt = mtime_ns(&meta);
        if size > max_bytes {
            snap.items.insert(
                key,
                LocalItem {
                    path: rel,
                    is_dir: false,
                    size,
                    sha256: String::new(),
                    md5: String::new(),
                    too_large: true,
                },
            );
            continue;
        }
        let cached = cache
            .get(rel.as_str())
            .filter(|c| c.size == size as i64 && c.mtime_ns == mt && mt != 0);
        let (sha256, md5) = match cached {
            Some(c) => (c.sha256.clone(), c.md5.clone()),
            None => match std::fs::read(entry.path()) {
                Ok(bytes) => {
                    let h = hash_bytes(&bytes);
                    (h.sha256, h.md5)
                }
                Err(e) => {
                    log::warn!("scan: cannot read {rel}: {e}");
                    continue;
                }
            },
        };
        new_cache.push((
            rel.as_str().to_string(),
            CachedHash {
                size: size as i64,
                mtime_ns: mt,
                sha256: sha256.clone(),
                md5: md5.clone(),
            },
        ));
        snap.items.insert(
            key,
            LocalItem {
                path: rel,
                is_dir: false,
                size,
                sha256,
                md5,
                too_large: false,
            },
        );
    }
    Ok((snap, new_cache))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_with_cache_and_ignores() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("P/sub")).unwrap();
        std::fs::write(d.path().join("P/a.txt"), "abc").unwrap();
        std::fs::write(d.path().join(".DS_Store"), "x").unwrap();
        std::fs::write(d.path().join("big.txt"), vec![b'x'; 100]).unwrap();
        let (snap, cache) = scan(d.path(), &HashMap::new(), 50).unwrap();
        assert!(snap.get(&RelPath::parse("p/A.TXT").unwrap()).is_some());
        assert!(snap.get(&RelPath::parse("P/sub").unwrap()).unwrap().is_dir);
        assert!(snap.get(&RelPath::parse(".DS_Store").unwrap()).is_none());
        assert!(
            snap.get(&RelPath::parse("big.txt").unwrap())
                .unwrap()
                .too_large
        );
        assert_eq!(
            snap.get(&RelPath::parse("P/a.txt").unwrap()).unwrap().md5,
            "900150983cd24fb0d6963f7d28e17f72"
        );
        let cache: HashMap<_, _> = cache.into_iter().collect();
        let (snap2, _) = scan(d.path(), &cache, 50).unwrap();
        assert_eq!(snap2.items.len(), snap.items.len());
    }
}

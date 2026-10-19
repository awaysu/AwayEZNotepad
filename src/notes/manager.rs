//! Note tree and file operations (create, rename, move, delete).
//!
//! Renames and moves are recorded in the sync database journal so the sync
//! engine can propagate them as moves (keeping the Drive file id) instead of
//! delete + re-create.

use super::paths::{self, RelPath, is_ignored_name, is_valid_name};
use super::{FsLock, storage};
use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct TreeNode {
    pub name: String,
    pub rel: RelPath,
    pub is_dir: bool,
    pub children: Vec<TreeNode>,
}

/// Recursively list the notes folder: folders first, then files, both sorted
/// case-insensitively. Symlinks and ignored names are skipped.
pub fn build_tree(root: &Path) -> Vec<TreeNode> {
    fn walk(root: &Path, dir: &Path, depth: usize) -> Vec<TreeNode> {
        let Ok(rd) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_ignored_name(&name) {
                continue;
            }
            let Ok(ft) = entry.file_type() else { continue };
            // The Todo note (start.txt in the root) is reached via the Todo
            // button, so it is not listed in the tree.
            if depth == 0 && ft.is_file() && name.eq_ignore_ascii_case(super::TODO_FILE_NAME) {
                continue;
            }
            if ft.is_symlink() {
                continue;
            }
            let Some(rel) = RelPath::from_fs(root, &entry.path()) else {
                continue;
            };
            if ft.is_dir() {
                let children = if depth < 64 {
                    walk(root, &entry.path(), depth + 1)
                } else {
                    Vec::new()
                };
                dirs.push(TreeNode {
                    name,
                    rel,
                    is_dir: true,
                    children,
                });
            } else if ft.is_file() {
                files.push(TreeNode {
                    name,
                    rel,
                    is_dir: false,
                    children: Vec::new(),
                });
            }
        }
        let sort =
            |a: &TreeNode, b: &TreeNode| paths::path_key(&a.name).cmp(&paths::path_key(&b.name));
        dirs.sort_by(sort);
        files.sort_by(sort);
        dirs.extend(files);
        dirs
    }
    walk(root, root, 0)
}

/// All folders (relative) under the root, depth-first, for "Move to…".
pub fn list_folders(nodes: &[TreeNode]) -> Vec<RelPath> {
    let mut out = Vec::new();
    fn rec(nodes: &[TreeNode], out: &mut Vec<RelPath>) {
        for n in nodes {
            if n.is_dir {
                out.push(n.rel.clone());
                rec(&n.children, out);
            }
        }
    }
    rec(nodes, &mut out);
    out
}

/// Records renames/moves for the sync engine.
pub trait MoveJournal: Send {
    fn record_move(&self, from: &RelPath, to: &RelPath);
}

pub struct NoteManager {
    pub root: PathBuf,
    pub app_trash: PathBuf,
    pub fs_lock: FsLock,
    journal: Option<Box<dyn MoveJournal>>,
}

impl NoteManager {
    pub fn new(root: PathBuf, app_trash: PathBuf, fs_lock: FsLock) -> Self {
        Self {
            root,
            app_trash,
            fs_lock,
            journal: None,
        }
    }

    pub fn set_journal(&mut self, journal: Box<dyn MoveJournal>) {
        self.journal = Some(journal);
    }

    pub fn abs(&self, rel: &RelPath) -> PathBuf {
        rel.to_fs(&self.root)
    }

    pub fn ensure_root(&self) -> Result<()> {
        fs::create_dir_all(&self.root)
            .with_context(|| format!("creating notes folder {}", self.root.display()))
    }

    /// Make sure the Todo note exists; returns its path.
    pub fn ensure_todo(&self) -> Result<RelPath> {
        let rel = RelPath::from_name(super::TODO_FILE_NAME).expect("valid name");
        let p = self.abs(&rel);
        if !p.exists() {
            let _g = self.fs_lock.lock().unwrap();
            storage::write_new(&p, super::TODO_WELCOME.as_bytes())?;
        }
        Ok(rel)
    }

    fn check_name(name: &str) -> Result<()> {
        if !is_valid_name(name) {
            bail!("invalid name: {name:?}");
        }
        if is_ignored_name(name) {
            bail!("names starting with '.' or temporary names are not allowed: {name:?}");
        }
        Ok(())
    }

    /// Does any entry in `dir` have a name equal to `name` ignoring case?
    fn name_taken(&self, dir: &Path, name: &str, except: Option<&str>) -> bool {
        let key = paths::path_key(name);
        fs::read_dir(dir)
            .map(|rd| {
                rd.flatten().any(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    paths::path_key(&n) == key && Some(n.as_str()) != except
                })
            })
            .unwrap_or(false)
    }

    /// Create an empty note. `.txt` is appended when the name has no extension.
    /// Never overwrites an existing file (the C# version did).
    pub fn create_note(&self, dir: Option<&RelPath>, name: &str) -> Result<RelPath> {
        let name = name.trim();
        let name = if paths::split_ext(name).1.is_empty() {
            format!("{name}.txt")
        } else {
            name.to_string()
        };
        Self::check_name(&name)?;
        let rel = RelPath::child_of(dir, &name);
        let p = self.abs(&rel);
        let parent = p.parent().unwrap_or(&self.root).to_path_buf();
        let _g = self.fs_lock.lock().unwrap();
        if self.name_taken(&parent, &name, None) {
            bail!("\"{name}\" already exists");
        }
        storage::write_new(&p, b"")?;
        Ok(rel)
    }

    pub fn create_folder(&self, dir: Option<&RelPath>, name: &str) -> Result<RelPath> {
        let name = name.trim();
        Self::check_name(name)?;
        let rel = RelPath::child_of(dir, name);
        let p = self.abs(&rel);
        let parent = p.parent().unwrap_or(&self.root).to_path_buf();
        let _g = self.fs_lock.lock().unwrap();
        if self.name_taken(&parent, name, None) {
            bail!("\"{name}\" already exists");
        }
        fs::create_dir_all(&p)?;
        Ok(rel)
    }

    pub fn rename(&self, rel: &RelPath, new_name: &str) -> Result<RelPath> {
        let new_name = new_name.trim();
        Self::check_name(new_name)?;
        let target = RelPath::child_of(rel.parent().as_ref(), new_name);
        if target == *rel {
            return Ok(target);
        }
        self.move_path(rel, &target)
    }

    /// Move `rel` into `dest_dir` (None = root), keeping its name.
    pub fn move_into(&self, rel: &RelPath, dest_dir: Option<&RelPath>) -> Result<RelPath> {
        if let Some(d) = dest_dir
            && d.is_within(rel)
        {
            bail!("cannot move a folder into itself");
        }
        let target = RelPath::child_of(dest_dir, rel.file_name());
        if target.key() == rel.key() {
            bail!("source and destination are the same");
        }
        self.move_path(rel, &target)
    }

    fn move_path(&self, from: &RelPath, to: &RelPath) -> Result<RelPath> {
        let src = self.abs(from);
        let dst = self.abs(to);
        let _g = self.fs_lock.lock().unwrap();
        if !src.exists() {
            bail!("{from} no longer exists");
        }
        let dst_parent = dst.parent().unwrap_or(&self.root).to_path_buf();
        let case_only = from.key() == to.key();
        if !case_only && self.name_taken(&dst_parent, to.file_name(), None) {
            bail!("\"{}\" already exists in the destination", to.file_name());
        }
        fs::create_dir_all(&dst_parent)?;
        if case_only {
            // Case-only rename on case-insensitive file systems needs a hop.
            let hop = src.with_file_name(format!(
                "{}{}",
                storage::TEMP_PREFIX,
                uuid::Uuid::new_v4().simple()
            ));
            fs::rename(&src, &hop)?;
            fs::rename(&hop, &dst)?;
        } else {
            fs::rename(&src, &dst).with_context(|| format!("moving {from} to {to}"))?;
        }
        if let Some(j) = &self.journal {
            j.record_move(from, to);
        }
        Ok(to.clone())
    }

    /// Delete to the OS recycle bin (or the app trash as fallback).
    pub fn delete(&self, rel: &RelPath, use_os_trash: bool) -> Result<()> {
        let p = self.abs(rel);
        let _g = self.fs_lock.lock().unwrap();
        if !p.exists() {
            return Err(anyhow!("{rel} no longer exists"));
        }
        storage::delete_to_trash(use_os_trash, &self.app_trash, rel, &p)
    }

    pub fn read(&self, rel: &RelPath) -> Result<storage::TextFile> {
        storage::read_text(&self.abs(rel))
    }

    /// Save atomically; returns the SHA-256 of what was written.
    pub fn save(&self, rel: &RelPath, text: &str, with_bom: bool) -> Result<String> {
        let bytes = storage::encode_text(text, with_bom);
        let _g = self.fs_lock.lock().unwrap();
        storage::atomic_write(&self.abs(rel), &bytes)?;
        Ok(crate::utils::sha256_hex(&bytes))
    }

    /// Current SHA-256 of a file on disk (None if missing).
    pub fn disk_hash(&self, rel: &RelPath) -> Option<String> {
        fs::read(self.abs(rel))
            .ok()
            .map(|b| crate::utils::sha256_hex(&b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct VecJournal(Arc<Mutex<Vec<(String, String)>>>);
    impl MoveJournal for VecJournal {
        fn record_move(&self, from: &RelPath, to: &RelPath) {
            self.0
                .lock()
                .unwrap()
                .push((from.to_string(), to.to_string()));
        }
    }

    type MoveLog = Arc<Mutex<Vec<(String, String)>>>;

    fn mgr() -> (tempfile::TempDir, NoteManager, MoveLog) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        let mut m = NoteManager::new(root, dir.path().join("Trash"), Default::default());
        m.ensure_root().unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        m.set_journal(Box::new(VecJournal(log.clone())));
        (dir, m, log)
    }

    #[test]
    fn create_rename_move_delete() {
        let (_d, m, log) = mgr();
        let n = m.create_note(None, "meeting").unwrap();
        assert_eq!(n.as_str(), "meeting.txt");
        assert!(
            m.create_note(None, "MEETING.txt").is_err(),
            "case-insensitive duplicate"
        );
        let f = m.create_folder(None, "Projects").unwrap();
        let moved = m.move_into(&n, Some(&f)).unwrap();
        assert_eq!(moved.as_str(), "Projects/meeting.txt");
        let renamed = m.rename(&moved, "notes.txt").unwrap();
        assert_eq!(renamed.as_str(), "Projects/notes.txt");
        assert!(m.move_into(&f, Some(&f)).is_err());
        let tree = build_tree(&m.root);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children[0].name, "notes.txt");
        m.delete(&renamed, false).unwrap();
        assert!(!m.abs(&renamed).exists());
        assert_eq!(log.lock().unwrap().len(), 2);
    }

    #[test]
    fn case_only_rename() {
        let (_d, m, _) = mgr();
        let n = m.create_note(None, "note").unwrap();
        let r = m.rename(&n, "Note.txt").unwrap();
        assert_eq!(r.as_str(), "Note.txt");
        let tree = build_tree(&m.root);
        assert_eq!(tree[0].name, "Note.txt");
    }

    #[test]
    fn todo_note_hidden_from_tree() {
        let (_d, m, _) = mgr();
        m.ensure_todo().unwrap();
        m.create_note(None, "other.txt").unwrap();
        let f = m.create_folder(None, "sub").unwrap();
        m.create_note(Some(&f), super::super::TODO_FILE_NAME)
            .unwrap();
        let tree = build_tree(&m.root);
        let names: Vec<&str> = tree.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["sub", "other.txt"]);
        assert_eq!(tree[0].children[0].name, super::super::TODO_FILE_NAME);
    }

    #[test]
    fn rejects_bad_names() {
        let (_d, m, _) = mgr();
        assert!(m.create_note(None, "a:b").is_err());
        assert!(m.create_note(None, ".hidden").is_err());
        assert!(m.create_folder(None, "..").is_err());
    }
}

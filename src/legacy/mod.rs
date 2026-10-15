//! Import from the original C# WPF awEZNotepad.
//!
//! The old app kept everything next to `awEZNotepad.exe`:
//! `Notepad\` (notes), `Backup\` (zips), `start.txt` (Todo) and
//! `awEZNotepad.exe.config` (`FONT_SIZE`, `SEARCH` = `a|b|c`, `LANGUAGE` =
//! `EN`/`CH`). Import only *reads* the old folder and copies into the new
//! Notes folder; it never modifies or deletes the source and never
//! overwrites existing notes.

use crate::notes::paths::{RelPath, is_ignored_name, numbered_variant};
use crate::notes::{TODO_FILE_NAME, TODO_WELCOME, storage};
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportKind {
    /// Copied to the same relative path.
    New,
    /// Same path already exists with identical content: skipped.
    Identical,
    /// Same path exists with different content: imported under a new name.
    Renamed,
}

#[derive(Clone, Debug)]
pub struct ImportItem {
    pub source: PathBuf,
    pub dest: RelPath,
    pub kind: ImportKind,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacySettings {
    pub font_size: Option<f32>,
    pub english: Option<bool>,
    pub search_history: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ImportPlan {
    pub source_dir: PathBuf,
    pub items: Vec<ImportItem>,
    pub folders: Vec<RelPath>,
    pub settings: Option<LegacySettings>,
    pub skipped: Vec<String>,
}

impl ImportPlan {
    pub fn count(&self, k: ImportKind) -> usize {
        self.items.iter().filter(|i| i.kind == k).count()
    }
}

/// Locate the old `Notepad` folder: accepts the app folder or `Notepad` itself.
fn find_notepad_dir(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join("Notepad");
    if candidate.is_dir() {
        return Some(candidate);
    }
    if dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("Notepad"))
    {
        return Some(dir.to_path_buf());
    }
    None
}

pub fn scan(source: &Path, notes_dir: &Path) -> Result<ImportPlan> {
    let app_dir = if source
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("Notepad"))
    {
        source.parent().unwrap_or(source).to_path_buf()
    } else {
        source.to_path_buf()
    };
    let notepad = find_notepad_dir(source);
    let todo = app_dir.join(TODO_FILE_NAME);
    if notepad.is_none() && !todo.is_file() {
        bail!(
            "no awEZNotepad data found in {} (expected a \"Notepad\" folder or start.txt)",
            source.display()
        );
    }
    let mut plan = ImportPlan {
        source_dir: app_dir.clone(),
        ..Default::default()
    };
    let mut reserved = std::collections::HashSet::new();

    if let Some(np) = &notepad {
        for entry in walkdir::WalkDir::new(np)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .flatten()
        {
            if entry.depth() == 0 {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(rel) = RelPath::from_fs(np, entry.path()) else {
                plan.skipped.push(entry.path().display().to_string());
                continue;
            };
            if entry.file_type().is_symlink() || rel.components().any(is_ignored_name) {
                plan.skipped.push(rel.to_string());
                continue;
            }
            if entry.file_type().is_dir() {
                plan.folders.push(rel);
            } else if entry.file_type().is_file() {
                let _ = name;
                let item = plan_item(entry.path(), rel, notes_dir, &mut reserved)?;
                plan.items.push(item);
            }
        }
    }

    if todo.is_file() {
        let rel = RelPath::from_name(TODO_FILE_NAME).unwrap();
        let dest = rel.to_fs(notes_dir);
        // A fresh install's placeholder Todo may be replaced.
        let placeholder = std::fs::read(&dest)
            .map(|b| storage::decode_text(&b).text.trim() == TODO_WELCOME)
            .unwrap_or(false);
        let mut item = plan_item(&todo, rel, notes_dir, &mut reserved)?;
        if placeholder && item.kind == ImportKind::Renamed {
            item.kind = ImportKind::New;
            item.dest = RelPath::from_name(TODO_FILE_NAME).unwrap();
        }
        plan.items.push(item);
    }

    let cfg = app_dir.join("awEZNotepad.exe.config");
    if let Ok(xml) = std::fs::read_to_string(&cfg) {
        plan.settings = Some(parse_legacy_config(&xml));
    }
    Ok(plan)
}

fn plan_item(
    src: &Path,
    rel: RelPath,
    notes_dir: &Path,
    reserved: &mut std::collections::HashSet<String>,
) -> Result<ImportItem> {
    let size = std::fs::metadata(src)?.len();
    let dest_abs = rel.to_fs(notes_dir);
    let (kind, dest) = if !dest_abs.exists() && !reserved.contains(&rel.key()) {
        (ImportKind::New, rel)
    } else if dest_abs.is_file() && std::fs::read(&dest_abs)? == std::fs::read(src)? {
        (ImportKind::Identical, rel)
    } else {
        let parent = rel.parent();
        let src_bytes = std::fs::read(src)?;
        let mut i = 2;
        loop {
            let cand = RelPath::child_of(
                parent.as_ref(),
                &numbered_variant(rel.file_name(), i)
                    .replace(&format!("({i})"), &format!("(legacy {i})")),
            );
            let cand_abs = cand.to_fs(notes_dir);
            if cand_abs.is_file() && std::fs::read(&cand_abs)? == src_bytes {
                // Imported before under this name.
                break (ImportKind::Identical, cand);
            }
            if !cand_abs.exists() && !reserved.contains(&cand.key()) {
                break (ImportKind::Renamed, cand);
            }
            i += 1;
        }
    };
    reserved.insert(dest.key());
    Ok(ImportItem {
        source: src.to_path_buf(),
        dest,
        kind,
        size,
    })
}

/// Parse `<add key="..." value="..." />` entries of the old App.config.
pub fn parse_legacy_config(xml: &str) -> LegacySettings {
    let mut out = LegacySettings::default();
    for chunk in xml.split("<add").skip(1) {
        let attr = |name: &str| -> Option<String> {
            let pat = format!("{name}=\"");
            let start = chunk.find(&pat)? + pat.len();
            let end = chunk[start..].find('"')? + start;
            Some(unescape_xml(&chunk[start..end]))
        };
        let (Some(k), Some(v)) = (attr("key"), attr("value")) else {
            continue;
        };
        match k.as_str() {
            "FONT_SIZE" => out.font_size = v.trim().parse().ok().filter(|f: &f32| *f > 0.0),
            "LANGUAGE" => out.english = Some(v.trim() == "EN"),
            "SEARCH" => {
                for s in v.split('|') {
                    if !s.is_empty() && !out.search_history.iter().any(|x| x == s) {
                        out.search_history.push(s.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    pub copied: usize,
    pub identical: usize,
    pub renamed: usize,
    pub errors: Vec<String>,
}

/// Copy files according to `plan`. Never overwrites: if a destination
/// appeared after the preview, a numbered name is used instead.
pub fn apply(plan: &ImportPlan, notes_dir: &Path) -> ImportReport {
    let mut r = ImportReport::default();
    for f in &plan.folders {
        if let Err(e) = std::fs::create_dir_all(f.to_fs(notes_dir)) {
            r.errors.push(format!("{f}: {e}"));
        }
    }
    for it in &plan.items {
        if it.kind == ImportKind::Identical {
            r.identical += 1;
            continue;
        }
        let bytes = match std::fs::read(&it.source) {
            Ok(b) => b,
            Err(e) => {
                r.errors.push(format!("{}: {e}", it.source.display()));
                continue;
            }
        };
        let mut dest = it.dest.clone();
        let is_placeholder_todo = it.dest.as_str() == TODO_FILE_NAME
            && std::fs::read(dest.to_fs(notes_dir))
                .map(|b| storage::decode_text(&b).text.trim() == TODO_WELCOME)
                .unwrap_or(false);
        let result = if is_placeholder_todo {
            storage::atomic_write(&dest.to_fs(notes_dir), &bytes)
        } else {
            let mut i = 2;
            while dest.to_fs(notes_dir).exists() {
                dest = RelPath::child_of(
                    it.dest.parent().as_ref(),
                    &numbered_variant(it.dest.file_name(), i),
                );
                i += 1;
            }
            storage::write_new(&dest.to_fs(notes_dir), &bytes)
        };
        match result {
            Ok(()) => {
                if it.kind == ImportKind::Renamed {
                    r.renamed += 1;
                } else {
                    r.copied += 1;
                }
            }
            Err(e) => r.errors.push(format!("{dest}: {e:#}")),
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_dir() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let np = d.path().join("Notepad");
        std::fs::create_dir_all(np.join("Work")).unwrap();
        std::fs::write(np.join("a.txt"), "\u{feff}old A").unwrap();
        std::fs::write(np.join("Work/b.txt"), "old B").unwrap();
        std::fs::write(d.path().join("start.txt"), "my todo").unwrap();
        std::fs::write(
            d.path().join("awEZNotepad.exe.config"),
            r#"<configuration><appSettings><add key="FONT_SIZE" value="22" />
            <add key="SEARCH" value="foo|bar|foo|" /><add key="LANGUAGE" value="EN" /></appSettings></configuration>"#,
        )
        .unwrap();
        d
    }

    #[test]
    fn imports_without_overwriting_and_leaves_source_intact() {
        let src = legacy_dir();
        let dst = tempfile::tempdir().unwrap();
        std::fs::write(dst.path().join("a.txt"), "new A").unwrap();
        std::fs::write(dst.path().join("start.txt"), TODO_WELCOME).unwrap();
        let plan = scan(src.path(), dst.path()).unwrap();
        assert_eq!(plan.count(ImportKind::Renamed), 1);
        assert_eq!(plan.count(ImportKind::New), 2);
        let s = plan.settings.clone().unwrap();
        assert_eq!(s.font_size, Some(22.0));
        assert_eq!(s.english, Some(true));
        assert_eq!(s.search_history, vec!["foo", "bar"]);

        let r = apply(&plan, dst.path());
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(
            std::fs::read_to_string(dst.path().join("a.txt")).unwrap(),
            "new A"
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("a (legacy 2).txt")).unwrap(),
            "\u{feff}old A"
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("Work/b.txt")).unwrap(),
            "old B"
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("start.txt")).unwrap(),
            "my todo"
        );
        // source untouched
        assert_eq!(
            std::fs::read_to_string(src.path().join("Notepad/a.txt")).unwrap(),
            "\u{feff}old A"
        );
        assert_eq!(
            std::fs::read_to_string(src.path().join("start.txt")).unwrap(),
            "my todo"
        );

        // Second import: everything identical or renamed again, nothing overwritten.
        let plan2 = scan(src.path(), dst.path()).unwrap();
        assert_eq!(plan2.count(ImportKind::Identical), 3);
    }

    #[test]
    fn accepts_notepad_folder_directly() {
        let src = legacy_dir();
        let dst = tempfile::tempdir().unwrap();
        let plan = scan(&src.path().join("Notepad"), dst.path()).unwrap();
        assert_eq!(plan.items.len(), 3);
    }

    #[test]
    fn rejects_unrelated_folder() {
        let d = tempfile::tempdir().unwrap();
        assert!(scan(d.path(), d.path()).is_err());
    }
}

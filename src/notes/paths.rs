//! Relative note paths and cross-platform file name rules.
//!
//! A [`RelPath`] is always relative to the Notes root, uses `/` as separator
//! and never contains `.`/`..` components, so it can never escape the root.
//! Comparisons that decide "is this the same file" use [`RelPath::key`], a
//! case-folded form, so behaviour is identical on case-sensitive (Linux) and
//! case-insensitive (Windows, macOS) file systems.

use std::fmt;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);

impl fmt::Debug for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RelPath({:?})", self.0)
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RelPath {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        RelPath::parse(&value).ok_or_else(|| format!("invalid relative path: {value}"))
    }
}

impl From<RelPath> for String {
    fn from(value: RelPath) -> Self {
        value.0
    }
}

impl RelPath {
    /// Parse a `/`- or `\`-separated relative path. Rejects empty, absolute,
    /// `.`/`..` and drive-prefixed paths.
    pub fn parse(s: &str) -> Option<RelPath> {
        let s = s.replace('\\', "/");
        let mut parts = Vec::new();
        for part in s.split('/') {
            if part.is_empty() {
                continue;
            }
            if part == "." || part == ".." || part.contains(':') && cfg!(windows) {
                return None;
            }
            if part.contains('\0') {
                return None;
            }
            parts.push(part);
        }
        if parts.is_empty() || s.starts_with('/') {
            return None;
        }
        Some(RelPath(parts.join("/")))
    }

    /// Build from a single, already validated name.
    pub fn from_name(name: &str) -> Option<RelPath> {
        if !is_valid_name(name) {
            return None;
        }
        Some(RelPath(name.to_string()))
    }

    /// Relative path of `abs` inside `root`, if it is inside.
    pub fn from_fs(root: &Path, abs: &Path) -> Option<RelPath> {
        let rel = abs.strip_prefix(root).ok()?;
        let mut parts = Vec::new();
        for c in rel.components() {
            match c {
                Component::Normal(p) => parts.push(p.to_str()?.to_string()),
                _ => return None,
            }
        }
        if parts.is_empty() {
            return None;
        }
        Some(RelPath(parts.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn to_fs(&self, root: &Path) -> PathBuf {
        let mut p = root.to_path_buf();
        for part in self.0.split('/') {
            p.push(part);
        }
        p
    }

    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    pub fn parent(&self) -> Option<RelPath> {
        self.0.rfind('/').map(|i| RelPath(self.0[..i].to_string()))
    }

    pub fn join(&self, name: &str) -> RelPath {
        RelPath(format!("{}/{}", self.0, name))
    }

    /// `parent/name`, or just `name` at the root.
    pub fn child_of(parent: Option<&RelPath>, name: &str) -> RelPath {
        match parent {
            Some(p) => p.join(name),
            None => RelPath(name.to_string()),
        }
    }

    pub fn depth(&self) -> usize {
        self.0.matches('/').count()
    }

    /// Case-folded comparison key.
    pub fn key(&self) -> String {
        path_key(&self.0)
    }

    /// True when `self` is `dir` or lies inside it (case-insensitive).
    pub fn is_within(&self, dir: &RelPath) -> bool {
        let k = self.key();
        let d = dir.key();
        k == d || k.starts_with(&(d + "/"))
    }

    /// Replace the leading `from` directory with `to` (used for folder moves).
    pub fn rebase(&self, from: &RelPath, to: &RelPath) -> Option<RelPath> {
        if self.key() == from.key() {
            return Some(to.clone());
        }
        if self.is_within(from) {
            let rest = &self.0[from.0.len() + 1..];
            return Some(to.join(rest));
        }
        None
    }

    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }
}

/// Case-folding used for path identity. Simple per-char lowercase keeps the
/// mapping deterministic across platforms.
pub fn path_key(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const INVALID_CHARS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Maximum file name length in bytes we allow (well below every platform limit).
pub const MAX_NAME_BYTES: usize = 200;

/// Whether `name` is a valid file/folder name on *all* supported platforms.
pub fn is_valid_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." || name.len() > MAX_NAME_BYTES {
        return false;
    }
    if name
        .chars()
        .any(|c| INVALID_CHARS.contains(&c) || c.is_control())
    {
        return false;
    }
    if name.ends_with('.') || name.ends_with(' ') || name.starts_with(' ') {
        return false;
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    !WINDOWS_RESERVED.contains(&stem.as_str())
}

/// Turn any (remote) name into a name valid on all platforms.
pub fn sanitize_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if INVALID_CHARS.contains(&c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    out = out.trim().trim_end_matches(['.', ' ']).to_string();
    if out.is_empty() || out == "." || out == ".." {
        out = "_".to_string();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    if WINDOWS_RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    if out.len() > MAX_NAME_BYTES {
        let (stem, ext) = split_ext(&out);
        let keep = MAX_NAME_BYTES.saturating_sub(ext.len());
        let mut cut = keep.min(stem.len());
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        out = format!("{}{}", &stem[..cut], ext);
    }
    out
}

/// Split `name.txt` into (`name`, `.txt`). Dot-files have no extension.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Name shown in the note list: `meeting.txt` → `meeting` (`.txt` in any
/// case). Other extensions, and a bare `.txt`, are shown as they are.
pub fn display_name(name: &str) -> &str {
    let (stem, ext) = split_ext(name);
    if ext.eq_ignore_ascii_case(".txt") {
        stem
    } else {
        name
    }
}

/// Rename of a note whose `.txt` was hidden: put the extension back when the
/// new name has none (`meeting.txt` renamed to `notes` → `notes.txt`).
pub fn restore_txt(old_name: &str, new_name: &str) -> String {
    let new_name = new_name.trim();
    let (_, old_ext) = split_ext(old_name);
    if old_ext.eq_ignore_ascii_case(".txt") && split_ext(new_name).1.is_empty() {
        format!("{new_name}{old_ext}")
    } else {
        new_name.to_string()
    }
}

/// `meeting.txt` + n → `meeting (n).txt`
pub fn numbered_variant(name: &str, n: usize) -> String {
    let (stem, ext) = split_ext(name);
    format!("{stem} ({n}){ext}")
}

/// `meeting.txt` → `meeting_conflict_macOS_20261015_120000.txt`
pub fn conflict_name(name: &str, device: &str, timestamp: &str) -> String {
    let (stem, ext) = split_ext(name);
    let device = sanitize_name(device).replace(' ', "-");
    format!("{stem}_conflict_{device}_{timestamp}{ext}")
}

/// True for names produced by [`conflict_name`].
pub fn is_conflict_name(name: &str) -> bool {
    let (stem, _) = split_ext(name);
    stem.contains("_conflict_")
}

/// Names that are never shown, synced or searched: our temp files, OS litter,
/// editor swap files and hidden dot-files.
pub fn is_ignored_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('.')
        || name.starts_with("~$")
        || lower == "thumbs.db"
        || lower == "desktop.ini"
        || lower.ends_with(".tmp")
        || lower.ends_with(".swp")
        || lower.ends_with('~')
}

#[cfg(test)]
mod tests {

    #[test]
    fn hides_txt_extension() {
        assert_eq!(display_name("meeting.txt"), "meeting");
        assert_eq!(display_name("Meeting.TXT"), "Meeting");
        assert_eq!(display_name("a.b.txt"), "a.b");
        assert_eq!(display_name("readme.md"), "readme.md");
        assert_eq!(display_name(".txt"), ".txt");
        assert_eq!(display_name("noext"), "noext");
        assert_eq!(restore_txt("meeting.txt", "notes"), "notes.txt");
        assert_eq!(restore_txt("meeting.TXT", " notes "), "notes.TXT");
        assert_eq!(restore_txt("meeting.txt", "notes.md"), "notes.md");
        assert_eq!(restore_txt("readme.md", "notes"), "notes");
        assert_eq!(restore_txt("folder", "other"), "other");
    }

    use super::*;

    #[test]
    fn parse_rejects_escape() {
        assert!(RelPath::parse("../x").is_none());
        assert!(RelPath::parse("a/../../x").is_none());
        assert!(RelPath::parse("/abs").is_none());
        assert!(RelPath::parse("").is_none());
        assert_eq!(RelPath::parse("a\\b.txt").unwrap().as_str(), "a/b.txt");
        assert_eq!(RelPath::parse("a//b.txt").unwrap().as_str(), "a/b.txt");
    }

    #[test]
    fn parent_join_rebase() {
        let p = RelPath::parse("Projects/a/b.txt").unwrap();
        assert_eq!(p.parent().unwrap().as_str(), "Projects/a");
        assert_eq!(p.file_name(), "b.txt");
        let from = RelPath::parse("projects").unwrap();
        let to = RelPath::parse("Archive/P").unwrap();
        assert_eq!(p.rebase(&from, &to).unwrap().as_str(), "Archive/P/a/b.txt");
        assert!(
            RelPath::parse("Projectsx/a")
                .unwrap()
                .rebase(&from, &to)
                .is_none()
        );
    }

    #[test]
    fn names() {
        assert!(is_valid_name("meeting.txt"));
        assert!(!is_valid_name("a:b.txt"));
        assert!(!is_valid_name("CON.txt"));
        assert!(!is_valid_name("trailing."));
        assert_eq!(sanitize_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(sanitize_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_name("x. "), "x");
        assert_eq!(numbered_variant("m.txt", 2), "m (2).txt");
        assert_eq!(
            conflict_name("meeting.txt", "macOS", "20261015_120000"),
            "meeting_conflict_macOS_20261015_120000.txt"
        );
        assert!(is_conflict_name(
            "meeting_conflict_macOS_20261015_120000.txt"
        ));
        assert!(is_ignored_name(".DS_Store"));
        assert!(is_ignored_name(".awez-tmp-123"));
        assert!(!is_ignored_name("notes.txt"));
    }

    #[test]
    fn keys_casefold() {
        let a = RelPath::parse("Note.TXT").unwrap();
        let b = RelPath::parse("note.txt").unwrap();
        assert_eq!(a.key(), b.key());
        assert_ne!(a, b);
    }
}

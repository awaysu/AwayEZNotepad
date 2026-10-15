//! Conflict helpers for the UI: find conflict copies, diff, merge template.

use crate::notes::paths::{RelPath, is_conflict_name, split_ext};
use similar::{ChangeTag, TextDiff};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct ConflictCopy {
    pub copy: RelPath,
    /// The note the copy belongs to, if it still exists.
    pub original: Option<RelPath>,
}

/// `meeting_conflict_macOS_20261015_120000.txt` → `meeting.txt`
pub fn original_name(copy_name: &str) -> Option<String> {
    let (stem, ext) = split_ext(copy_name);
    let idx = stem.rfind("_conflict_")?;
    Some(format!("{}{}", &stem[..idx], ext))
}

/// All conflict copies under the notes folder (from any device).
pub fn scan_conflict_copies(root: &Path) -> Vec<ConflictCopy> {
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if !e.file_type().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if !is_conflict_name(&name) {
            continue;
        }
        let Some(copy) = RelPath::from_fs(root, e.path()) else {
            continue;
        };
        let original = original_name(&name).and_then(|n| {
            let p = RelPath::child_of(copy.parent().as_ref(), &n);
            p.to_fs(root).is_file().then_some(p)
        });
        out.push(ConflictCopy { copy, original });
    }
    out.sort_by(|a, b| a.copy.cmp(&b.copy));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum DiffTag {
    Same,
    Removed,
    Added,
}

/// Line diff from `a` (this device) to `b` (other version).
pub fn diff_lines(a: &str, b: &str) -> Vec<(DiffTag, String)> {
    TextDiff::from_lines(a, b)
        .iter_all_changes()
        .map(|c| {
            let tag = match c.tag() {
                ChangeTag::Equal => DiffTag::Same,
                ChangeTag::Delete => DiffTag::Removed,
                ChangeTag::Insert => DiffTag::Added,
            };
            (tag, c.value().trim_end_matches(['\n', '\r']).to_string())
        })
        .collect()
}

/// Text containing both versions with git-style markers around each
/// differing hunk, for manual merging.
pub fn merge_template(mine: &str, theirs: &str, mine_label: &str, theirs_label: &str) -> String {
    let diff = TextDiff::from_lines(mine, theirs);
    let mut out = String::new();
    for op in diff.ops() {
        let (tag, old, new) = op.as_tag_tuple();
        match tag {
            similar::DiffTag::Equal => {
                for c in diff.iter_changes(op) {
                    out.push_str(c.value());
                }
            }
            _ => {
                let old_text: String = mine_lines(mine, old);
                let new_text: String = mine_lines(theirs, new);
                out.push_str(&format!("<<<<<<< {mine_label}\n"));
                push_block(&mut out, &old_text);
                out.push_str("=======\n");
                push_block(&mut out, &new_text);
                out.push_str(&format!(">>>>>>> {theirs_label}\n"));
            }
        }
    }
    out
}

fn mine_lines(text: &str, range: std::ops::Range<usize>) -> String {
    text.split_inclusive('\n')
        .skip(range.start)
        .take(range.len())
        .collect()
}

fn push_block(out: &mut String, s: &str) {
    out.push_str(s);
    if !s.is_empty() && !s.ends_with('\n') {
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_names() {
        assert_eq!(
            original_name("meeting_conflict_macOS_20261015_120000.txt").as_deref(),
            Some("meeting.txt")
        );
        assert_eq!(original_name("plain.txt"), None);
    }

    #[test]
    fn merge_markers() {
        let m = merge_template("a\nb\nc\n", "a\nB\nc\n", "mine", "theirs");
        assert_eq!(m, "a\n<<<<<<< mine\nb\n=======\nB\n>>>>>>> theirs\nc\n");
        let d = diff_lines("a\nb\n", "a\nc\n");
        assert_eq!(d[0], (DiffTag::Same, "a".into()));
        assert!(d.contains(&(DiffTag::Removed, "b".into())));
        assert!(d.contains(&(DiffTag::Added, "c".into())));
    }

    #[test]
    fn finds_copies() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("m.txt"), "a").unwrap();
        std::fs::write(d.path().join("m_conflict_Linux_20261015_120000.txt"), "b").unwrap();
        let c = scan_conflict_copies(d.path());
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].original.as_ref().unwrap().as_str(), "m.txt");
    }
}

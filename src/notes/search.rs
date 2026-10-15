//! Full-text search running on a background thread, with cancellation.
//!
//! Results report 1-based line and column (in characters) plus the absolute
//! character offset so the editor can select the match.

use super::paths::{RelPath, is_ignored_name};
use super::storage;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

pub const MAX_RESULTS: usize = 10_000;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const BATCH: usize = 200;

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub rel: RelPath,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column in characters.
    pub col: usize,
    /// Character offset of the match from the start of the document.
    pub char_offset: usize,
    pub match_chars: usize,
    /// The matching line (trimmed for display).
    pub line_text: String,
}

#[derive(Debug)]
pub enum SearchEvent {
    Hits(u64, Vec<SearchHit>),
    Done {
        id: u64,
        total: usize,
        files: usize,
        cancelled: bool,
        truncated: bool,
    },
}

#[derive(Clone, Debug)]
pub enum SearchScope {
    /// Search a single document using the given (possibly unsaved) content.
    Current { rel: RelPath, content: String },
    /// Search every file under `root`; `overrides` supplies unsaved editor
    /// content that must be used instead of the file on disk.
    All {
        root: PathBuf,
        overrides: HashMap<RelPath, String>,
    },
}

#[derive(Clone)]
pub struct SearchHandle {
    pub id: u64,
    cancel: Arc<AtomicBool>,
}

impl SearchHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn fold(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c, // multi-char lowercase: keep 1:1 mapping
    }
}

/// Find all matches of `needle` in `text`. Pure function, used by tests.
pub fn find_in_text(
    rel: &RelPath,
    text: &str,
    needle: &str,
    ignore_case: bool,
    out: &mut Vec<SearchHit>,
    limit: usize,
) {
    if needle.is_empty() {
        return;
    }
    let needle: Vec<char> = if ignore_case {
        needle.chars().map(fold).collect()
    } else {
        needle.chars().collect()
    };
    let mut line_start_char = 0usize;
    for (line_idx, line) in text.split('\n').enumerate() {
        let chars: Vec<char> = if ignore_case {
            line.chars().map(fold).collect()
        } else {
            line.chars().collect()
        };
        if chars.len() >= needle.len() {
            let mut i = 0;
            while i + needle.len() <= chars.len() {
                if chars[i..i + needle.len()] == needle[..] {
                    if out.len() >= limit {
                        return;
                    }
                    let display: String = line.trim_end_matches('\r').chars().take(240).collect();
                    out.push(SearchHit {
                        rel: rel.clone(),
                        line: line_idx + 1,
                        col: i + 1,
                        char_offset: line_start_char + i,
                        match_chars: needle.len(),
                        line_text: display,
                    });
                    i += needle.len().max(1);
                } else {
                    i += 1;
                }
            }
        }
        line_start_char += line.chars().count() + 1;
    }
}

/// Start a search on a new thread. Events are sent to `tx`; `notify` is
/// called after each batch (used to request a UI repaint).
pub fn spawn_search(
    id: u64,
    scope: SearchScope,
    needle: String,
    ignore_case: bool,
    tx: Sender<SearchEvent>,
    notify: impl Fn() + Send + 'static,
) -> SearchHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = SearchHandle {
        id,
        cancel: cancel.clone(),
    };
    std::thread::Builder::new()
        .name("search".into())
        .spawn(move || {
            let mut total = 0usize;
            let mut files = 0usize;
            let mut truncated = false;
            let mut batch = Vec::new();
            let flush = |batch: &mut Vec<SearchHit>| {
                if !batch.is_empty() {
                    let _ = tx.send(SearchEvent::Hits(id, std::mem::take(batch)));
                    notify();
                }
            };
            match scope {
                SearchScope::Current { rel, content } => {
                    files = 1;
                    find_in_text(
                        &rel,
                        &content,
                        &needle,
                        ignore_case,
                        &mut batch,
                        MAX_RESULTS,
                    );
                    total = batch.len();
                    truncated = total >= MAX_RESULTS;
                    flush(&mut batch);
                }
                SearchScope::All { root, overrides } => {
                    let mut seen_overrides = std::collections::HashSet::new();
                    let walker = walkdir::WalkDir::new(&root)
                        .follow_links(false)
                        .sort_by_file_name()
                        .into_iter()
                        .filter_entry(|e| {
                            e.depth() == 0 || !is_ignored_name(&e.file_name().to_string_lossy())
                        });
                    for entry in walker.flatten() {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        if !entry.file_type().is_file() {
                            continue;
                        }
                        let Some(rel) = RelPath::from_fs(&root, entry.path()) else {
                            continue;
                        };
                        let before = batch.len();
                        if let Some(text) = overrides.get(&rel) {
                            seen_overrides.insert(rel.clone());
                            find_in_text(
                                &rel,
                                text,
                                &needle,
                                ignore_case,
                                &mut batch,
                                MAX_RESULTS - total,
                            );
                        } else {
                            let name = entry.file_name().to_string_lossy();
                            if storage::is_binary_extension(&name) {
                                continue;
                            }
                            if entry.metadata().map(|m| m.len()).unwrap_or(0) > MAX_FILE_BYTES {
                                continue;
                            }
                            let Ok(bytes) = std::fs::read(entry.path()) else {
                                continue;
                            };
                            if storage::looks_binary(&bytes) {
                                continue;
                            }
                            let text = storage::decode_text(&bytes).text;
                            find_in_text(
                                &rel,
                                &text,
                                &needle,
                                ignore_case,
                                &mut batch,
                                MAX_RESULTS - total,
                            );
                        }
                        files += 1;
                        total += batch.len() - before;
                        if total >= MAX_RESULTS {
                            truncated = true;
                            break;
                        }
                        if batch.len() >= BATCH {
                            flush(&mut batch);
                        }
                    }
                    // Unsaved documents not yet on disk.
                    for (rel, text) in &overrides {
                        if !seen_overrides.contains(rel) && total < MAX_RESULTS {
                            let before = batch.len();
                            find_in_text(
                                rel,
                                text,
                                &needle,
                                ignore_case,
                                &mut batch,
                                MAX_RESULTS - total,
                            );
                            total += batch.len() - before;
                        }
                    }
                    flush(&mut batch);
                }
            }
            let _ = tx.send(SearchEvent::Done {
                id,
                total,
                files,
                cancelled: cancel.load(Ordering::Relaxed),
                truncated,
            });
            notify();
        })
        .expect("spawn search thread");
    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_all_occurrences_with_positions() {
        let rel = RelPath::parse("a.txt").unwrap();
        let mut out = Vec::new();
        find_in_text(
            &rel,
            "Hello hello\n中文 HELLO",
            "hello",
            true,
            &mut out,
            100,
        );
        assert_eq!(out.len(), 3);
        assert_eq!((out[0].line, out[0].col, out[0].char_offset), (1, 1, 0));
        assert_eq!((out[1].line, out[1].col, out[1].char_offset), (1, 7, 6));
        assert_eq!((out[2].line, out[2].col, out[2].char_offset), (2, 4, 15));
        out.clear();
        find_in_text(&rel, "Hello hello", "hello", false, &mut out, 100);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].col, 7);
    }

    #[test]
    fn background_search_uses_overrides_and_skips_binary() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "needle on disk").unwrap();
        std::fs::write(dir.path().join("b.bin"), b"needle\0binary").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/c.txt"), "no match").unwrap();
        let mut overrides = HashMap::new();
        overrides.insert(
            RelPath::parse("sub/c.txt").unwrap(),
            "unsaved needle".to_string(),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_search(
            1,
            SearchScope::All {
                root: dir.path().to_path_buf(),
                overrides,
            },
            "NEEDLE".into(),
            true,
            tx,
            || {},
        );
        let mut hits = Vec::new();
        loop {
            match rx.recv().unwrap() {
                SearchEvent::Hits(_, h) => hits.extend(h),
                SearchEvent::Done { total, .. } => {
                    assert_eq!(total, 2);
                    break;
                }
            }
        }
        let names: Vec<_> = hits.iter().map(|h| h.rel.to_string()).collect();
        assert!(names.contains(&"a.txt".to_string()));
        assert!(names.contains(&"sub/c.txt".to_string()));
    }
}

//! Debounced recursive file watcher for the Notes folder.
//!
//! Detects changes made by external programs (another editor, a restore,
//! the sync engine itself). Events are coalesced for `DEBOUNCE` before the
//! callback runs, so a burst of writes produces one notification.

use super::paths::{RelPath, is_ignored_name};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(800);

pub struct NotesWatcher {
    _watcher: RecommendedWatcher,
}

impl NotesWatcher {
    /// Start watching `root`. `on_change` receives the set of changed
    /// relative paths (may be empty when only directories changed).
    pub fn start(
        root: PathBuf,
        on_change: impl Fn(Vec<RelPath>) + Send + 'static,
    ) -> notify::Result<Self> {
        let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = notify::recommended_watcher(tx)?;
        watcher.watch(&root, RecursiveMode::Recursive)?;
        std::thread::Builder::new()
            .name("notes-watcher".into())
            .spawn(move || {
                loop {
                    // Block for the first event, then drain until quiet.
                    let Ok(first) = rx.recv() else { return };
                    let mut changed = BTreeSet::new();
                    let mut relevant = false;
                    let mut handle = |ev: notify::Result<notify::Event>| {
                        if let Ok(ev) = ev {
                            if matches!(ev.kind, notify::EventKind::Access(_)) {
                                return;
                            }
                            for p in ev.paths {
                                let name = p
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                if is_ignored_name(&name) {
                                    continue;
                                }
                                relevant = true;
                                if let Some(rel) = RelPath::from_fs(&root, &p) {
                                    changed.insert(rel);
                                }
                            }
                        }
                    };
                    handle(first);
                    while let Ok(ev) = rx.recv_timeout(DEBOUNCE) {
                        handle(ev);
                    }
                    if relevant {
                        on_change(changed.into_iter().collect());
                    }
                }
            })
            .expect("spawn watcher thread");
        Ok(Self { _watcher: watcher })
    }
}

#![allow(dead_code)]

pub mod fake_drive;

use away_ez_notepad::notes::{NoteManager, RelPath};
use away_ez_notepad::sync::database::{self as db, DbMoveJournal};
use away_ez_notepad::sync::engine::{EngineConfig, SyncEngine, SyncError, SyncReport};
use away_ez_notepad::sync::google_drive::{DriveClient, GoogleAuth, OAuthConfig, RetryPolicy};
use fake_drive::{FakeDrive, REFRESH_TOKEN};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// One simulated computer: its own notes folder, sync.db and engine.
pub struct Device {
    pub name: String,
    pub dir: tempfile::TempDir,
    pub root: PathBuf,
    pub engine: SyncEngine,
    pub fs_lock: away_ez_notepad::notes::FsLock,
}

pub fn client_for(base: &str, token_url: &str) -> DriveClient {
    let http = reqwest::Client::new();
    let cfg = OAuthConfig {
        client_id: "test-client".into(),
        client_secret: Some("not-a-secret".into()),
        auth_url: format!("{base}/auth"),
        token_url: token_url.into(),
        revoke_url: format!("{base}/revoke"),
        scope: "https://www.googleapis.com/auth/drive.file".into(),
    };
    let auth = Arc::new(GoogleAuth::new(cfg, http.clone(), REFRESH_TOKEN.into()));
    DriveClient::new(http, base, auth, RetryPolicy::fast())
}

impl Device {
    pub fn new(fake: &FakeDrive, name: &str) -> Device {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        let fs_lock: away_ez_notepad::notes::FsLock = Default::default();
        let engine = Self::make_engine(
            &dir,
            &root,
            name,
            &fake.base,
            &fake.token_url(),
            fs_lock.clone(),
        );
        Device {
            name: name.into(),
            dir,
            root,
            engine,
            fs_lock,
        }
    }

    fn make_engine(
        dir: &tempfile::TempDir,
        root: &std::path::Path,
        name: &str,
        base: &str,
        token_url: &str,
        fs_lock: away_ez_notepad::notes::FsLock,
    ) -> SyncEngine {
        let conn = db::open(&dir.path().join("Internal/sync.db")).unwrap();
        SyncEngine::new(
            EngineConfig {
                notes_root: root.to_path_buf(),
                app_trash: dir.path().join("Internal/Trash"),
                device: name.into(),
                max_file_bytes: 5 * 1024 * 1024,
                lang: away_ez_notepad::config::Language::En,
            },
            conn,
            client_for(base, token_url),
            fs_lock,
        )
    }

    /// Network down: point the client at a closed port.
    pub fn go_offline(&mut self) {
        self.engine = Self::make_engine(
            &self.dir,
            &self.root,
            &self.name,
            "http://127.0.0.1:9",
            "http://127.0.0.1:9/token",
            self.fs_lock.clone(),
        );
    }

    /// Network back / app restarted: brand-new engine on the same disk state.
    pub fn restart(&mut self, fake: &FakeDrive) {
        self.engine = Self::make_engine(
            &self.dir,
            &self.root,
            &self.name,
            &fake.base,
            &fake.token_url(),
            self.fs_lock.clone(),
        );
    }

    pub async fn sync(&mut self) -> SyncReport {
        match self.engine.sync(false).await {
            Ok(r) => r,
            Err(e) => panic!("{}: sync failed: {e}", self.name),
        }
    }

    pub async fn try_sync(&mut self) -> Result<SyncReport, SyncError> {
        self.engine.sync(false).await
    }

    pub fn manager(&self) -> NoteManager {
        let mut m = NoteManager::new(
            self.root.clone(),
            self.dir.path().join("Trash2"),
            self.fs_lock.clone(),
        );
        m.set_journal(Box::new(
            DbMoveJournal::open(&self.dir.path().join("Internal/sync.db")).unwrap(),
        ));
        m
    }

    pub fn write(&self, rel: &str, content: &str) {
        let p = RelPath::parse(rel).unwrap().to_fs(&self.root);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    pub fn mkdir(&self, rel: &str) {
        std::fs::create_dir_all(RelPath::parse(rel).unwrap().to_fs(&self.root)).unwrap();
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(RelPath::parse(rel).unwrap().to_fs(&self.root)).ok()
    }

    pub fn remove(&self, rel: &str) {
        let p = RelPath::parse(rel).unwrap().to_fs(&self.root);
        if p.is_dir() {
            std::fs::remove_dir_all(p).unwrap();
        } else {
            std::fs::remove_file(p).unwrap();
        }
    }

    /// Path → content for every file and folder (folders end with '/').
    pub fn tree(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for e in walkdir::WalkDir::new(&self.root).min_depth(1) {
            let e = e.unwrap();
            let rel = RelPath::from_fs(&self.root, e.path()).unwrap();
            if e.file_type().is_dir() {
                out.insert(format!("{rel}/"), String::new());
            } else {
                out.insert(rel.to_string(), std::fs::read_to_string(e.path()).unwrap());
            }
        }
        out
    }

    pub fn conflicts(&self) -> Vec<db::ConflictRecord> {
        db::open_conflicts(self.engine.db()).unwrap()
    }

    pub fn files_matching(&self, needle: &str) -> Vec<String> {
        self.tree()
            .into_keys()
            .filter(|k| k.contains(needle))
            .collect()
    }
}

/// Sync all devices repeatedly until nothing changes (max 4 rounds).
pub async fn settle(devices: &mut [&mut Device]) {
    for _ in 0..4 {
        let mut changed = 0;
        for d in devices.iter_mut() {
            changed += d.sync().await.total();
        }
        if changed == 0 {
            return;
        }
    }
}

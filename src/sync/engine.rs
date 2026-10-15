//! Sync engine: pull remote changes → scan local → plan → execute, repeated
//! until a pass produces no actions.
//!
//! Safety properties:
//! - Every local write re-checks its precondition (file still has the base
//!   hash / target still free) under the shared [`FsLock`] right before
//!   writing, so edits made during a sync are never overwritten.
//! - Uploads to existing files first re-read the Drive metadata and abort if
//!   the remote changed since our base (optimistic concurrency).
//! - Creates use pre-generated ids stored in `pending_ops`; a retry after a
//!   crash or lost response gets 409 instead of creating a duplicate.
//! - Deletions only touch unmodified items and go to a trash (local app
//!   trash / Drive trash).
//! - A large deletion wave pauses sync until the user confirms.

use super::database::{self as db, Entry, Kind, PendingOp, keys};
use super::google_drive::{DriveClient, DriveError, DriveFile};
use super::local_scan::{self, LocalSnapshot};
use super::messages::Msg;
use super::planner::{self, Action, ConflictKind, Op, RemoteTree};
use crate::notes::FsLock;
use crate::notes::paths::{self, RelPath, numbered_variant};
use crate::notes::storage;
use crate::utils::{ContentHash, hash_bytes, now_rfc3339};
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::PathBuf;

const MAX_PASSES: usize = 8;
/// Deletion waves at or above this size (and > half of all notes) need confirmation.
pub const MASS_DELETE_MIN: usize = 10;

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub notes_root: PathBuf,
    pub app_trash: PathBuf,
    pub device: String,
    pub max_file_bytes: u64,
    /// Language of sync log / conflict messages.
    pub lang: crate::config::Language,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Drive(#[from] DriveError),
    #[error("{count} of {total} notes would be deleted")]
    MassDeletion { count: usize, total: usize },
    #[error("{0}")]
    Local(String),
}

impl From<anyhow::Error> for SyncError {
    fn from(e: anyhow::Error) -> Self {
        SyncError::Local(format!("{e:#}"))
    }
}
impl From<rusqlite::Error> for SyncError {
    fn from(e: rusqlite::Error) -> Self {
        SyncError::Local(format!("database / 資料庫: {e}"))
    }
}

#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub moved: usize,
    pub deleted_local: usize,
    pub deleted_remote: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub passes: usize,
    pub changed_local_paths: Vec<RelPath>,
    pub notices: Vec<String>,
}

impl SyncReport {
    pub fn total(&self) -> usize {
        self.uploaded + self.downloaded + self.moved + self.deleted_local + self.deleted_remote
    }
}

/// Outcome of executing one action.
enum Done {
    Applied,
    /// Precondition no longer holds; the next pass re-plans.
    Skipped,
}

pub struct SyncEngine {
    pub cfg: EngineConfig,
    db: Connection,
    drive: DriveClient,
    fs_lock: FsLock,
    id_pool: Vec<String>,
    failed: HashSet<String>,
}

impl SyncEngine {
    pub fn new(cfg: EngineConfig, db: Connection, drive: DriveClient, fs_lock: FsLock) -> Self {
        Self {
            cfg,
            db,
            drive,
            fs_lock,
            id_pool: Vec::new(),
            failed: HashSet::new(),
        }
    }

    pub fn db(&self) -> &Connection {
        &self.db
    }

    pub fn db_mut(&mut self) -> &mut Connection {
        &mut self.db
    }

    pub fn drive(&self) -> &DriveClient {
        &self.drive
    }

    fn msg(&self) -> Msg {
        Msg::new(self.cfg.lang)
    }

    fn log(&self, level: &str, msg: &str) {
        match level {
            "error" => log::error!("{msg}"),
            "warn" => log::warn!("{msg}"),
            _ => log::info!("{msg}"),
        }
        db::log(&self.db, level, msg);
    }

    // ------------------------------------------------------------ public API

    /// One full sync. `allow_mass_delete` overrides the deletion guard once.
    pub async fn sync(&mut self, allow_mass_delete: bool) -> Result<SyncReport, SyncError> {
        if !self.cfg.notes_root.is_dir() {
            return Err(SyncError::Local(
                self.msg()
                    .notes_missing(&self.cfg.notes_root.display().to_string()),
            ));
        }
        self.failed.clear();
        let mut report = SyncReport::default();
        let root_id = self.ensure_root().await?;
        self.recover_pending_ops(&root_id).await?;
        let root_id = self.pull_remote(root_id).await?;

        for pass in 0..MAX_PASSES {
            report.passes = pass + 1;
            let (plan, _) = self.make_plan(&root_id, true)?;
            let actions: Vec<Action> = plan
                .actions
                .into_iter()
                .filter(|a| !self.failed.contains(&a.key()))
                .collect();
            for n in plan.notices {
                if !report.notices.contains(&n) {
                    report.notices.push(n);
                }
            }
            if actions.is_empty() {
                break;
            }
            let deletions = plan.local_file_deletes + plan.remote_file_trashes;
            if !allow_mass_delete
                && deletions >= MASS_DELETE_MIN
                && deletions * 2 > plan.tracked_files
            {
                return Err(SyncError::MassDeletion {
                    count: deletions,
                    total: plan.tracked_files,
                });
            }
            for action in actions {
                match self.execute(&root_id, &action, &mut report).await {
                    Ok(_) => {}
                    Err(SyncError::Drive(e))
                        if e.is_transient() || matches!(e, DriveError::AuthRequired(_)) =>
                    {
                        return Err(SyncError::Drive(e));
                    }
                    Err(e) => {
                        report.failed += 1;
                        self.failed.insert(action.key());
                        let m = self.msg();
                        self.log(
                            "error",
                            &m.action_failed(action.op, action.path.as_str(), &m.sync_error(&e)),
                        );
                    }
                }
            }
        }
        db::set_meta(&self.db, keys::LAST_SYNC_AT, &now_rfc3339())?;
        let _ = db::prune_tombstones(&self.db, 90);
        if report.total() > 0 || report.conflicts > 0 {
            let m = self.msg().summary(&report);
            self.log("info", &m);
        }
        Ok(report)
    }

    /// Number of local changes not yet in Drive, computed offline against
    /// the last known remote state.
    pub fn pending_count(&mut self) -> Result<usize, SyncError> {
        let Some(root_id) = db::get_meta(&self.db, keys::ROOT_FOLDER_ID)? else {
            let (snap, _) = local_scan::scan(
                &self.cfg.notes_root,
                &Default::default(),
                self.cfg.max_file_bytes,
            )?;
            return Ok(snap.items.values().filter(|i| !i.too_large).count());
        };
        let (plan, _) = self.make_plan(&root_id, false)?;
        Ok(plan.remote_writes())
    }

    // ------------------------------------------------------------ root folder

    async fn ensure_root(&mut self) -> Result<String, SyncError> {
        if let Some(id) = db::get_meta(&self.db, keys::ROOT_FOLDER_ID)? {
            return Ok(id);
        }
        let mut candidates = self.drive.find_root_folders().await?;
        candidates.sort_by(|a, b| {
            let am = a.prop(super::google_drive::props::ROOT).is_none();
            let bm = b.prop(super::google_drive::props::ROOT).is_none();
            (am, &a.created_time, &a.id).cmp(&(bm, &b.created_time, &b.id))
        });
        if candidates.len() > 1 {
            let m = self
                .msg()
                .multiple_roots(candidates.len(), &candidates[0].id);
            self.log("warn", &m);
        }
        let root = match candidates.into_iter().next() {
            Some(f) => f,
            None => {
                let m = self.msg().creating_root();
                self.log("info", &m);
                self.drive.create_root_folder().await?
            }
        };
        db::set_meta(&self.db, keys::ROOT_FOLDER_ID, &root.id)?;
        db::delete_meta(&self.db, keys::PAGE_TOKEN)?;
        db::upsert_remote_item(&self.db, &root.to_item())?;
        Ok(root.id)
    }

    /// The app folder was trashed/deleted in Drive. Local notes are kept and
    /// re-uploaded into a fresh (or another existing) folder.
    async fn handle_root_lost(&mut self) -> Result<String, SyncError> {
        let m = self.msg().root_lost();
        self.log("warn", &m);
        db::reset_remote_mapping(&mut self.db)?;
        self.ensure_root().await
    }

    // ------------------------------------------------------------ pull

    async fn full_listing(&mut self, root_id: &str) -> Result<bool, SyncError> {
        let start = self.drive.start_page_token().await?;
        let root = match self.drive.get_file(root_id).await {
            Ok(f) if !f.trashed => f,
            Ok(_) | Err(DriveError::NotFound) => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        let files = self.drive.list_tree(root_id).await?;
        let tx = self.db.transaction()?;
        db::clear_remote_items(&tx)?;
        db::upsert_remote_item(&tx, &root.to_item())?;
        for f in &files {
            db::upsert_remote_item(&tx, &f.to_item())?;
        }
        db::set_meta(&tx, keys::PAGE_TOKEN, &start)?;
        tx.commit()?;
        Ok(true)
    }

    /// Bring the remote mirror up to date. Returns the (possibly new) root id.
    async fn pull_remote(&mut self, mut root_id: String) -> Result<String, SyncError> {
        for _ in 0..3 {
            let token = db::get_meta(&self.db, keys::PAGE_TOKEN)?;
            let ok = match token {
                None => self.full_listing(&root_id).await?,
                Some(tok) => match self.drive.all_changes_since(&tok).await {
                    Ok((changes, new_token)) => {
                        let mut root_gone = false;
                        let tx = self.db.transaction()?;
                        for c in changes {
                            match c.file {
                                Some(f) if !c.removed => {
                                    if f.id == root_id && f.trashed {
                                        root_gone = true;
                                    }
                                    db::upsert_remote_item(&tx, &f.to_item())?;
                                }
                                _ => {
                                    if c.file_id == root_id {
                                        root_gone = true;
                                    }
                                    db::delete_remote_item(&tx, &c.file_id)?;
                                }
                            }
                        }
                        db::set_meta(&tx, keys::PAGE_TOKEN, &new_token)?;
                        tx.commit()?;
                        !root_gone
                    }
                    Err(DriveError::InvalidPageToken) => {
                        let m = self.msg().token_expired();
                        self.log("warn", &m);
                        db::delete_meta(&self.db, keys::PAGE_TOKEN)?;
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                },
            };
            if ok {
                return Ok(root_id);
            }
            root_id = self.handle_root_lost().await?;
        }
        Err(SyncError::Local(self.msg().root_failed()))
    }

    // ------------------------------------------------------------ crash recovery

    /// Finish or drop operations interrupted by a crash or lost response.
    async fn recover_pending_ops(&mut self, root_id: &str) -> Result<(), SyncError> {
        for op in db::pending_ops(&self.db)? {
            let Some(rid) = op.remote_id.clone() else {
                db::delete_pending_op(&self.db, &op.op_id)?;
                continue;
            };
            if op.kind != "create_file" && op.kind != "create_folder" {
                db::delete_pending_op(&self.db, &op.op_id)?;
                continue;
            }
            match self.drive.get_file(&rid).await {
                Ok(f) if !f.trashed => {
                    // The create reached Drive. Link it if the local item is
                    // still there; otherwise the planner trashes it.
                    let path = RelPath::parse(&op.path);
                    let local = path
                        .as_ref()
                        .and_then(|p| self.read_local(p).map(|b| (p.clone(), b)));
                    let is_folder = op.kind == "create_folder";
                    let tx = self.db.transaction()?;
                    db::upsert_remote_item(&tx, &f.to_item())?;
                    if let Some(p) = path.as_ref()
                        && db::entry_by_remote(&tx, &f.id)?.is_none()
                        && (is_folder && p.to_fs(&self.cfg.notes_root).is_dir() || local.is_some())
                    {
                        let h = local.as_ref().map(|(_, b)| hash_bytes(b));
                        let base_sha = h
                            .as_ref()
                            .filter(|h| Some(&h.md5) == f.md5_checksum.as_ref())
                            .map(|h| h.sha256.clone());
                        let mut e = entry_from_file(
                            op.uid.clone().unwrap_or_else(new_uid),
                            if is_folder { Kind::Folder } else { Kind::File },
                            p.clone(),
                            &f,
                            None,
                        );
                        if !is_folder {
                            e.base_sha256 = base_sha.or(Some(String::from("?")));
                        }
                        db::upsert_entry(&tx, &e)?;
                    }
                    db::delete_pending_op(&tx, &op.op_id)?;
                    tx.commit()?;
                    let m = self.msg().recovered_upload(&op.path);
                    self.log("info", &m);
                }
                Ok(_) | Err(DriveError::NotFound) => {
                    db::delete_pending_op(&self.db, &op.op_id)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        let _ = root_id;
        Ok(())
    }

    // ------------------------------------------------------------ planning

    fn make_plan(
        &mut self,
        root_id: &str,
        syncing: bool,
    ) -> Result<(planner::Plan, LocalSnapshot), SyncError> {
        db::apply_local_moves(&mut self.db)?;
        let cache = db::load_local_cache(&self.db)?;
        let (mut snap, new_cache) =
            local_scan::scan(&self.cfg.notes_root, &cache, self.cfg.max_file_bytes)?;
        {
            let tx = self.db.transaction()?;
            db::replace_local_cache(&tx, &new_cache)?;
            tx.commit()?;
        }
        for dup in &snap.case_duplicates {
            log::warn!("{dup} differs from another name only by letter case; not synced");
        }
        self.detect_external_moves(&snap)?;
        let entries = db::all_entries(&self.db)?;
        let items = db::all_remote_items(&self.db)?;
        let tree = RemoteTree::build(root_id, &items);
        if syncing {
            self.yield_placeholder_todo(&entries, &mut snap, &tree)?;
        }
        Ok((planner::plan(&entries, &snap, &tree), snap))
    }

    /// A fresh install creates `start.txt` containing only "Welcome!". If it
    /// was never edited and Drive already has a Todo (from another
    /// computer), the placeholder must not compete with the real Todo as a
    /// conflict: move it to the sync trash so the real one is downloaded.
    fn yield_placeholder_todo(
        &mut self,
        entries: &[Entry],
        snap: &mut LocalSnapshot,
        tree: &RemoteTree,
    ) -> Result<(), SyncError> {
        let Some(todo) = RelPath::from_name(crate::notes::TODO_FILE_NAME) else {
            return Ok(());
        };
        if entries.iter().any(|e| e.local_path.key() == todo.key()) {
            return Ok(());
        }
        let placeholder = hash_bytes(crate::notes::TODO_WELCOME.as_bytes());
        let Some(local) = snap.get(&todo) else {
            return Ok(());
        };
        if local.is_dir || local.sha256 != placeholder.sha256 {
            return Ok(());
        }
        let remote_has_todo = tree.nodes.values().any(|n| {
            !n.item.is_folder
                && n.path.key() == todo.key()
                && n.item.md5.as_deref() != Some(placeholder.md5.as_str())
        });
        if !remote_has_todo {
            return Ok(());
        }
        {
            let _g = self.fs_lock.lock().unwrap();
            let abs = todo.to_fs(&self.cfg.notes_root);
            // Re-check under the lock: never touch an edited Todo.
            match std::fs::read(&abs) {
                Ok(b) if b == crate::notes::TODO_WELCOME.as_bytes() => {
                    storage::move_to_app_trash(&self.cfg.app_trash, &todo, &abs)?;
                }
                _ => return Ok(()),
            }
        }
        snap.items.remove(&todo.key());
        log::info!("replacing the untouched placeholder Todo with the Todo from Google Drive");
        Ok(())
    }

    /// A tracked file vanished and an untracked file with exactly the same
    /// content appeared: treat it as a move made outside the app.
    fn detect_external_moves(&mut self, snap: &LocalSnapshot) -> Result<(), SyncError> {
        let entries = db::all_entries(&self.db)?;
        let tracked: HashSet<String> = entries.iter().map(|e| e.local_path.key()).collect();
        let missing: Vec<&Entry> = entries
            .iter()
            .filter(|e| e.kind == Kind::File && snap.get(&e.local_path).is_none())
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        for e in missing {
            let Some(sha) = &e.base_sha256 else { continue };
            let cands: Vec<_> = snap
                .items
                .values()
                .filter(|i| !i.is_dir && &i.sha256 == sha && !tracked.contains(&i.path.key()))
                .collect();
            let same_hash_missing = entries
                .iter()
                .filter(|o| {
                    o.base_sha256.as_ref() == Some(sha) && snap.get(&o.local_path).is_none()
                })
                .count();
            if cands.len() == 1 && same_hash_missing == 1 {
                db::rebase_local_paths(&self.db, &e.local_path, &cands[0].path)?;
                log::info!(
                    "detected external move {} -> {}",
                    e.local_path,
                    cands[0].path
                );
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ execution helpers

    fn read_local(&self, p: &RelPath) -> Option<Vec<u8>> {
        let abs = p.to_fs(&self.cfg.notes_root);
        if abs.is_file() {
            std::fs::read(abs).ok()
        } else {
            None
        }
    }

    /// Current local directory of remote folder `parent_id` (Some(None) = root).
    /// Resolved at execution time because earlier actions in the same pass
    /// may have moved the folder.
    fn local_dir_of_remote(
        &self,
        root_id: &str,
        parent_id: Option<&str>,
    ) -> Result<Option<Option<RelPath>>, SyncError> {
        let Some(pid) = parent_id else {
            return Ok(None);
        };
        if pid == root_id {
            return Ok(Some(None));
        }
        Ok(db::entry_by_remote(&self.db, pid)?
            .filter(|e| e.kind == Kind::Folder)
            .map(|e| Some(e.local_path)))
    }

    /// Re-anchor a planned target path under the parent folder's current
    /// local location, keeping the planned file name.
    fn current_target(
        &self,
        root_id: &str,
        remote_id: &str,
        planned: &RelPath,
    ) -> Result<RelPath, SyncError> {
        let parent = db::remote_item(&self.db, remote_id)?.and_then(|r| r.parent_id);
        Ok(
            match self.local_dir_of_remote(root_id, parent.as_deref())? {
                Some(dir) => RelPath::child_of(dir.as_ref(), planned.file_name()),
                None => planned.clone(),
            },
        )
    }

    /// Drive id of the folder that contains `p` locally.
    fn parent_remote_id(&self, root_id: &str, p: &RelPath) -> Result<Option<String>, SyncError> {
        match p.parent() {
            None => Ok(Some(root_id.to_string())),
            Some(pp) => Ok(db::entry_by_path(&self.db, &pp)?
                .filter(|e| e.kind == Kind::Folder)
                .map(|e| e.remote_id)),
        }
    }

    async fn next_id(&mut self) -> Result<String, DriveError> {
        if self.id_pool.is_empty() {
            self.id_pool = self.drive.generate_ids(50).await?;
            self.id_pool.reverse();
        }
        self.id_pool
            .pop()
            .ok_or_else(|| DriveError::Other("generateIds returned no ids".into()))
    }

    async fn download_verified(
        &mut self,
        remote_id: &str,
    ) -> Result<Option<(Vec<u8>, DriveFile)>, SyncError> {
        let meta = match self.drive.get_file(remote_id).await {
            Ok(f) => f,
            Err(DriveError::NotFound) => {
                db::delete_remote_item(&self.db, remote_id)?;
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        db::upsert_remote_item(&self.db, &meta.to_item())?;
        if meta.trashed {
            return Ok(None);
        }
        let bytes = self
            .drive
            .download(remote_id, self.cfg.max_file_bytes)
            .await?;
        if let Some(md5) = &meta.md5_checksum
            && &hash_bytes(&bytes).md5 != md5
        {
            // Changed while downloading; try again next pass.
            return Ok(None);
        }
        Ok(Some((bytes, meta)))
    }

    /// First free path for `name` in `dir` (numbered variants on collision).
    fn free_path(&self, dir: Option<&RelPath>, name: &str) -> RelPath {
        let mut cand = RelPath::child_of(dir, name);
        let mut i = 2;
        while self.path_taken(&cand) {
            cand = RelPath::child_of(dir, &numbered_variant(name, i));
            i += 1;
        }
        cand
    }

    fn path_taken(&self, p: &RelPath) -> bool {
        let abs = p.to_fs(&self.cfg.notes_root);
        if abs.exists() {
            return true;
        }
        // Case-insensitive check on case-sensitive file systems too.
        let dir = abs.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let key = paths::path_key(p.file_name());
        std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .any(|e| paths::path_key(&e.file_name().to_string_lossy()) == key)
            })
            .unwrap_or(false)
    }

    // ------------------------------------------------------------ execution

    async fn execute(
        &mut self,
        root_id: &str,
        a: &Action,
        report: &mut SyncReport,
    ) -> Result<Done, SyncError> {
        let entry = match &a.uid {
            Some(uid) => db::entry_by_uid(&self.db, uid)?,
            None => None,
        };
        if a.uid.is_some() && entry.is_none() {
            return Ok(Done::Skipped);
        }
        match a.op {
            Op::Link => self.op_link(a),
            Op::Rebase => self.op_rebase(entry.unwrap()),
            Op::Forget => {
                let e = entry.unwrap();
                db::delete_entry(&self.db, &e.uid)?;
                if let Some(kind) = a.conflict {
                    let detail = match kind {
                        ConflictKind::DeletedLocallyEditedRemotely => {
                            self.msg().detail_deleted_here_edited_there()
                        }
                        _ => self.msg().detail_edited_here_deleted_there(),
                    };
                    let device = db::remote_item(&self.db, &e.remote_id)?.and_then(|r| r.device);
                    db::add_conflict(
                        &self.db,
                        kind.as_str(),
                        &a.path,
                        None,
                        &detail,
                        device.as_deref(),
                    )?;
                    report.conflicts += 1;
                    let m = self.msg().conflict_log(a.path.as_str(), &detail);
                    self.log("warn", &m);
                }
                Ok(Done::Applied)
            }
            Op::CreateLocalFolder => {
                let rid = a.remote_id.as_deref().unwrap();
                let Some(r) = db::remote_item(&self.db, rid)? else {
                    return Ok(Done::Skipped);
                };
                let path = self.current_target(root_id, rid, &a.path)?;
                {
                    let _g = self.fs_lock.lock().unwrap();
                    let abs = path.to_fs(&self.cfg.notes_root);
                    if abs.is_file() || db::entry_by_path(&self.db, &path)?.is_some() {
                        return Ok(Done::Skipped);
                    }
                    std::fs::create_dir_all(&abs).map_err(anyhow::Error::from)?;
                }
                let e = entry_from_item(new_uid(), Kind::Folder, path.clone(), &r, None);
                db::upsert_entry(&self.db, &e)?;
                report.changed_local_paths.push(path);
                Ok(Done::Applied)
            }
            Op::CreateRemoteFolder | Op::Upload => self.op_create_remote(root_id, a, report).await,
            Op::Download => {
                let rid = a.remote_id.clone().unwrap();
                let Some((bytes, meta)) = self.download_verified(&rid).await? else {
                    return Ok(Done::Skipped);
                };
                let path = self.current_target(root_id, &rid, &a.path)?;
                let h = hash_bytes(&bytes);
                {
                    let _g = self.fs_lock.lock().unwrap();
                    if self.path_taken(&path) {
                        return Ok(Done::Skipped);
                    }
                    storage::atomic_write(&path.to_fs(&self.cfg.notes_root), &bytes)?;
                }
                let e = entry_from_file(new_uid(), Kind::File, path.clone(), &meta, Some(&h));
                db::upsert_entry(&self.db, &e)?;
                report.downloaded += 1;
                report.changed_local_paths.push(path);
                Ok(Done::Applied)
            }
            Op::PullContent => {
                let e = entry.unwrap();
                let Some((bytes, meta)) = self.download_verified(&e.remote_id).await? else {
                    return Ok(Done::Skipped);
                };
                let h = hash_bytes(&bytes);
                {
                    let _g = self.fs_lock.lock().unwrap();
                    let current = self.read_local(&e.local_path);
                    let unchanged = current
                        .as_ref()
                        .is_some_and(|b| Some(crate::utils::sha256_hex(b)) == e.base_sha256);
                    if !unchanged {
                        return Ok(Done::Skipped); // edited meanwhile → conflict next pass
                    }
                    storage::atomic_write(&e.local_path.to_fs(&self.cfg.notes_root), &bytes)?;
                }
                let mut ne = e.clone();
                set_base_content(&mut ne, &meta, &h);
                db::upsert_entry(&self.db, &ne)?;
                report.downloaded += 1;
                report.changed_local_paths.push(e.local_path.clone());
                Ok(Done::Applied)
            }
            Op::PushContent => {
                let e = entry.unwrap();
                let Some(bytes) = self.read_local(&e.local_path) else {
                    return Ok(Done::Skipped);
                };
                let h = hash_bytes(&bytes);
                if Some(&h.sha256) == e.base_sha256.as_ref() {
                    return Ok(Done::Skipped);
                }
                // Optimistic concurrency: the remote must still be at our base.
                let current = match self.drive.get_file(&e.remote_id).await {
                    Ok(f) => f,
                    Err(DriveError::NotFound) => {
                        db::delete_remote_item(&self.db, &e.remote_id)?;
                        return Ok(Done::Skipped);
                    }
                    Err(err) => return Err(err.into()),
                };
                db::upsert_remote_item(&self.db, &current.to_item())?;
                if current.trashed || current.md5_checksum != e.base_md5 {
                    return Ok(Done::Skipped); // remote changed → re-plan (conflict)
                }
                let op_id =
                    self.begin_op("update", &e.local_path, Some(&e.remote_id), Some(&e.uid))?;
                let name = e.local_path.file_name().to_string();
                let f = self
                    .drive
                    .update_content(&e.remote_id, &name, &bytes, &self.cfg.device)
                    .await?;
                let mut ne = e.clone();
                set_base_content(&mut ne, &f, &h);
                let tx = self.db.transaction()?;
                db::upsert_remote_item(&tx, &f.to_item())?;
                db::upsert_entry(&tx, &ne)?;
                db::delete_pending_op(&tx, &op_id)?;
                tx.commit()?;
                if f.md5_checksum.as_deref() != Some(h.md5.as_str()) {
                    let m = self.msg().checksum_mismatch(e.local_path.as_str());
                    self.log("warn", &m);
                }
                report.uploaded += 1;
                Ok(Done::Applied)
            }
            Op::ConflictCopy => self.op_conflict_copy(a, entry, report).await,
            Op::MoveLocal => {
                let e = entry.unwrap();
                let Some(r) = db::remote_item(&self.db, &e.remote_id)? else {
                    return Ok(Done::Skipped);
                };
                let Some(dir) = self.local_dir_of_remote(root_id, r.parent_id.as_deref())? else {
                    return Ok(Done::Skipped); // parent not known locally yet
                };
                let wanted = RelPath::child_of(dir.as_ref(), a.path.file_name());
                if wanted == e.local_path {
                    return Ok(Done::Skipped);
                }
                let target;
                {
                    let _g = self.fs_lock.lock().unwrap();
                    let src = e.local_path.to_fs(&self.cfg.notes_root);
                    if !src.exists() {
                        return Ok(Done::Skipped);
                    }
                    let case_only = e.local_path.key() == wanted.key();
                    target = if case_only {
                        wanted.clone()
                    } else {
                        self.free_path(wanted.parent().as_ref(), wanted.file_name())
                    };
                    let dst = target.to_fs(&self.cfg.notes_root);
                    if let Some(p) = dst.parent() {
                        std::fs::create_dir_all(p).map_err(anyhow::Error::from)?;
                    }
                    if case_only {
                        let hop = src.with_file_name(format!(
                            "{}{}",
                            storage::TEMP_PREFIX,
                            uuid::Uuid::new_v4().simple()
                        ));
                        std::fs::rename(&src, &hop).map_err(anyhow::Error::from)?;
                        std::fs::rename(&hop, &dst).map_err(anyhow::Error::from)?;
                    } else {
                        std::fs::rename(&src, &dst).map_err(anyhow::Error::from)?;
                    }
                }
                let tx = self.db.transaction()?;
                db::rebase_local_paths(&tx, &e.local_path, &target)?;
                let mut ne = db::entry_by_uid(&tx, &e.uid)?.unwrap();
                ne.base_parent_id = r.parent_id.clone().unwrap_or_default();
                ne.base_name = r.name.clone();
                db::upsert_entry(&tx, &ne)?;
                tx.commit()?;
                report.moved += 1;
                report.changed_local_paths.push(target);
                Ok(Done::Applied)
            }
            Op::MoveRemote => {
                let e = entry.unwrap();
                let Some(r) = db::remote_item(&self.db, &e.remote_id)? else {
                    return Ok(Done::Skipped);
                };
                let Some(parent) = self.parent_remote_id(root_id, &e.local_path)? else {
                    return Ok(Done::Skipped); // parent folder not uploaded yet
                };
                let name = e.local_path.file_name().to_string();
                let old_parent = r.parent_id.clone();
                let (add, remove) = if old_parent.as_deref() == Some(parent.as_str()) {
                    (None, None)
                } else {
                    (Some(parent.as_str()), old_parent.as_deref())
                };
                let op_id =
                    self.begin_op("move", &e.local_path, Some(&e.remote_id), Some(&e.uid))?;
                let f = match self.drive.move_file(&e.remote_id, &name, add, remove).await {
                    Ok(f) => f,
                    Err(DriveError::NotFound) => {
                        db::delete_pending_op(&self.db, &op_id)?;
                        db::delete_remote_item(&self.db, &e.remote_id)?;
                        return Ok(Done::Skipped);
                    }
                    Err(err) => return Err(err.into()),
                };
                let mut ne = e.clone();
                ne.base_parent_id = parent;
                ne.base_name = f.name.clone();
                let tx = self.db.transaction()?;
                db::upsert_remote_item(&tx, &f.to_item())?;
                db::upsert_entry(&tx, &ne)?;
                db::delete_pending_op(&tx, &op_id)?;
                if a.conflict == Some(ConflictKind::RenameRename) {
                    db::add_conflict(
                        &tx,
                        ConflictKind::RenameRename.as_str(),
                        &e.local_path,
                        None,
                        &Msg::new(self.cfg.lang).detail_renamed_both(&r.name),
                        r.device.as_deref(),
                    )?;
                    report.conflicts += 1;
                }
                tx.commit()?;
                report.moved += 1;
                Ok(Done::Applied)
            }
            Op::TrashRemote => {
                let e = entry.unwrap();
                let op_id =
                    self.begin_op("trash", &e.local_path, Some(&e.remote_id), Some(&e.uid))?;
                match self.drive.trash(&e.remote_id).await {
                    Ok(f) => db::upsert_remote_item(&self.db, &f.to_item())?,
                    Err(DriveError::NotFound) => db::delete_remote_item(&self.db, &e.remote_id)?,
                    Err(err) => return Err(err.into()),
                }
                let tx = self.db.transaction()?;
                db::delete_entry(&tx, &e.uid)?;
                db::add_tombstone(&tx, &e.remote_id, &e.local_path, "local-delete")?;
                db::delete_pending_op(&tx, &op_id)?;
                tx.commit()?;
                report.deleted_remote += 1;
                Ok(Done::Applied)
            }
            Op::DeleteLocal => {
                let e = entry.unwrap();
                {
                    let _g = self.fs_lock.lock().unwrap();
                    let abs = e.local_path.to_fs(&self.cfg.notes_root);
                    match e.kind {
                        Kind::File => {
                            if let Some(bytes) = self.read_local(&e.local_path) {
                                if Some(crate::utils::sha256_hex(&bytes)) != e.base_sha256 {
                                    return Ok(Done::Skipped); // edited meanwhile
                                }
                                storage::move_to_app_trash(
                                    &self.cfg.app_trash,
                                    &e.local_path,
                                    &abs,
                                )?;
                            }
                        }
                        Kind::Folder => {
                            if abs.is_dir() {
                                let has_content = std::fs::read_dir(&abs)
                                    .map(|rd| {
                                        rd.flatten().any(|c| {
                                            !paths::is_ignored_name(
                                                &c.file_name().to_string_lossy(),
                                            )
                                        })
                                    })
                                    .unwrap_or(true);
                                if has_content {
                                    // Something new appeared inside: keep it.
                                    db::delete_entry(&self.db, &e.uid)?;
                                    return Ok(Done::Applied);
                                }
                                std::fs::remove_dir_all(&abs).map_err(anyhow::Error::from)?;
                            }
                        }
                    }
                }
                let tx = self.db.transaction()?;
                db::delete_entry(&tx, &e.uid)?;
                db::add_tombstone(&tx, &e.remote_id, &e.local_path, "remote-delete")?;
                tx.commit()?;
                if e.kind == Kind::File {
                    report.deleted_local += 1;
                }
                report.changed_local_paths.push(e.local_path.clone());
                Ok(Done::Applied)
            }
        }
    }

    fn begin_op(
        &self,
        kind: &str,
        path: &RelPath,
        remote_id: Option<&str>,
        uid: Option<&str>,
    ) -> Result<String, SyncError> {
        let op = PendingOp {
            op_id: uuid::Uuid::new_v4().to_string(),
            kind: kind.into(),
            path: path.as_str().into(),
            remote_id: remote_id.map(str::to_string),
            uid: uid.map(str::to_string),
            attempts: 0,
            last_error: None,
        };
        db::insert_pending_op(&self.db, &op)?;
        Ok(op.op_id)
    }

    fn op_link(&mut self, a: &Action) -> Result<Done, SyncError> {
        let rid = a.remote_id.as_deref().unwrap();
        let Some(r) = db::remote_item(&self.db, rid)? else {
            return Ok(Done::Skipped);
        };
        let h = if a.is_folder {
            None
        } else {
            match self.read_local(&a.path) {
                Some(b) => Some(hash_bytes(&b)),
                None => return Ok(Done::Skipped),
            }
        };
        if let Some(h) = &h
            && r.md5.as_deref() != Some(h.md5.as_str())
        {
            return Ok(Done::Skipped);
        }
        let kind = if a.is_folder {
            Kind::Folder
        } else {
            Kind::File
        };
        let e = entry_from_item(new_uid(), kind, a.path.clone(), &r, h.as_ref());
        db::upsert_entry(&self.db, &e)?;
        Ok(Done::Applied)
    }

    fn op_rebase(&mut self, e: Entry) -> Result<Done, SyncError> {
        let Some(r) = db::remote_item(&self.db, &e.remote_id)? else {
            return Ok(Done::Skipped);
        };
        let mut ne = e.clone();
        if e.kind == Kind::File {
            let Some(bytes) = self.read_local(&e.local_path) else {
                return Ok(Done::Skipped);
            };
            let h = hash_bytes(&bytes);
            if r.md5.as_deref() != Some(h.md5.as_str()) {
                return Ok(Done::Skipped);
            }
            ne.base_sha256 = Some(h.sha256);
            ne.base_md5 = r.md5.clone();
            ne.base_size = Some(h.size as i64);
        }
        ne.base_parent_id = r.parent_id.clone().unwrap_or_default();
        ne.base_name = r.name.clone();
        ne.remote_version = r.version;
        ne.remote_modified = r.modified.clone();
        ne.last_synced_at = now_rfc3339();
        db::upsert_entry(&self.db, &ne)?;
        Ok(Done::Applied)
    }

    async fn op_create_remote(
        &mut self,
        root_id: &str,
        a: &Action,
        report: &mut SyncReport,
    ) -> Result<Done, SyncError> {
        let is_folder = a.op == Op::CreateRemoteFolder;
        let abs = a.path.to_fs(&self.cfg.notes_root);
        let bytes = if is_folder {
            if !abs.is_dir() {
                return Ok(Done::Skipped);
            }
            None
        } else {
            match self.read_local(&a.path) {
                Some(b) if b.len() as u64 <= self.cfg.max_file_bytes => Some(b),
                _ => return Ok(Done::Skipped),
            }
        };
        let Some(parent) = self.parent_remote_id(root_id, &a.path)? else {
            return Ok(Done::Skipped);
        };
        if db::entry_by_path(&self.db, &a.path)?.is_some() {
            return Ok(Done::Skipped);
        }
        let uid = new_uid();
        let id = self.next_id().await?;
        let kind_str = if is_folder {
            "create_folder"
        } else {
            "create_file"
        };
        let op = PendingOp {
            op_id: uuid::Uuid::new_v4().to_string(),
            kind: kind_str.into(),
            path: a.path.as_str().into(),
            remote_id: Some(id.clone()),
            uid: Some(uid.clone()),
            attempts: 0,
            last_error: None,
        };
        db::insert_pending_op(&self.db, &op)?;
        let name = a.path.file_name().to_string();
        let result = match &bytes {
            None => self.drive.create_folder(&id, &name, &parent, &uid).await,
            Some(b) => {
                self.drive
                    .create_file(&id, &name, &parent, b, &uid, &self.cfg.device)
                    .await
            }
        };
        let f = match result {
            Ok(f) => f,
            // Idempotent retry: an earlier attempt already created it.
            Err(DriveError::AlreadyExists) => self.drive.get_file(&id).await?,
            Err(e) => {
                db::mark_pending_failed(&self.db, &op.op_id, &e.to_string())?;
                return Err(e.into());
            }
        };
        let h = bytes.as_ref().map(|b| hash_bytes(b));
        let kind = if is_folder { Kind::Folder } else { Kind::File };
        let e = entry_from_file(uid, kind, a.path.clone(), &f, h.as_ref());
        let tx = self.db.transaction()?;
        db::upsert_remote_item(&tx, &f.to_item())?;
        db::upsert_entry(&tx, &e)?;
        db::delete_pending_op(&tx, &op.op_id)?;
        tx.commit()?;
        if !is_folder {
            report.uploaded += 1;
        }
        Ok(Done::Applied)
    }

    async fn op_conflict_copy(
        &mut self,
        a: &Action,
        entry: Option<Entry>,
        report: &mut SyncReport,
    ) -> Result<Done, SyncError> {
        let rid = a.remote_id.clone().unwrap();
        let Some((bytes, meta)) = self.download_verified(&rid).await? else {
            return Ok(Done::Skipped);
        };
        let h = hash_bytes(&bytes);
        let device = meta
            .prop(super::google_drive::props::DEVICE)
            .map(str::to_string)
            .unwrap_or_else(|| "cloud".into());
        let copy_name =
            paths::conflict_name(a.path.file_name(), &device, &crate::utils::file_timestamp());
        let copy;
        {
            let _g = self.fs_lock.lock().unwrap();
            copy = self.free_path(a.path.parent().as_ref(), &copy_name);
            storage::write_new(&copy.to_fs(&self.cfg.notes_root), &bytes)?;
        }
        // The original path now tracks the remote file with the remote
        // content as base, so the local edit is uploaded on the next pass;
        // the remote edit is preserved in the conflict copy (uploaded too).
        let e = match entry {
            Some(mut e) => {
                set_base_content(&mut e, &meta, &h);
                e
            }
            None => entry_from_file(new_uid(), Kind::File, a.path.clone(), &meta, Some(&h)),
        };
        let kind = a.conflict.unwrap_or(ConflictKind::EditEdit);
        let tx = self.db.transaction()?;
        db::upsert_entry(&tx, &e)?;
        db::add_conflict(
            &tx,
            kind.as_str(),
            &a.path,
            Some(&copy),
            &Msg::new(self.cfg.lang).detail_edited_both(),
            Some(&device),
        )?;
        tx.commit()?;
        let m = self.msg().conflict_copy_log(a.path.as_str(), copy.as_str());
        self.log("warn", &m);
        report.conflicts += 1;
        report.downloaded += 1;
        report.changed_local_paths.push(copy);
        Ok(Done::Applied)
    }
}

pub fn new_uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn entry_from_file(
    uid: String,
    kind: Kind,
    path: RelPath,
    f: &DriveFile,
    h: Option<&ContentHash>,
) -> Entry {
    entry_from_item(uid, kind, path, &f.to_item(), h)
}

fn entry_from_item(
    uid: String,
    kind: Kind,
    path: RelPath,
    r: &db::RemoteItem,
    h: Option<&ContentHash>,
) -> Entry {
    Entry {
        uid,
        kind,
        local_path: path,
        remote_id: r.id.clone(),
        base_parent_id: r.parent_id.clone().unwrap_or_default(),
        base_name: r.name.clone(),
        base_sha256: h.map(|h| h.sha256.clone()),
        base_md5: if kind == Kind::File {
            r.md5.clone().or_else(|| h.map(|h| h.md5.clone()))
        } else {
            None
        },
        base_size: h.map(|h| h.size as i64),
        remote_version: r.version,
        remote_modified: r.modified.clone(),
        last_synced_at: now_rfc3339(),
    }
}

fn set_base_content(e: &mut Entry, f: &DriveFile, h: &ContentHash) {
    let it = f.to_item();
    e.base_sha256 = Some(h.sha256.clone());
    e.base_md5 = it.md5.or_else(|| Some(h.md5.clone()));
    e.base_size = Some(h.size as i64);
    e.remote_version = it.version;
    e.remote_modified = it.modified;
    e.last_synced_at = now_rfc3339();
}

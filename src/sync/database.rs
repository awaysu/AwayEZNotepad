//! SQLite sync state (`Internal/sync.db`). Never contains OAuth tokens.
//!
//! Tables:
//! - `entries`: one row per synced item: local path ↔ Drive file id, plus
//!   the *base* (last agreed) state used for the 3-way diff.
//! - `remote_items`: local mirror of the Drive folder, maintained via
//!   `changes.list`.
//! - `local_cache`: (size, mtime) → hash cache to avoid re-hashing.
//! - `local_moves`: journal of renames/moves done inside the app.
//! - `pending_ops`: persistent queue of in-flight remote operations (crash
//!   recovery + idempotent retry).
//! - `conflicts`: conflict records shown in the UI.
//! - `tombstones`: deleted Drive ids (prevents resurrection).
//! - `sync_log`: recent sync messages.
//! - `meta`: key/value: root folder id, page token, account, …
//!
//! Schema version lives in `PRAGMA user_version`; see [`MIGRATIONS`].

use crate::notes::RelPath;
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use std::path::Path;

/// Ordered migrations; index + 1 = resulting schema version.
const MIGRATIONS: &[&str] = &[
    // v1
    r#"
    CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE entries (
        uid            TEXT PRIMARY KEY,
        kind           TEXT NOT NULL CHECK (kind IN ('file','folder')),
        local_path     TEXT NOT NULL,
        remote_id      TEXT NOT NULL UNIQUE,
        base_parent_id TEXT NOT NULL,
        base_name      TEXT NOT NULL,
        base_sha256    TEXT,
        base_md5       TEXT,
        base_size      INTEGER,
        remote_version INTEGER,
        remote_modified TEXT,
        last_synced_at TEXT NOT NULL
    );
    CREATE INDEX entries_local_path ON entries(local_path);
    CREATE TABLE remote_items (
        id        TEXT PRIMARY KEY,
        name      TEXT NOT NULL,
        parent_id TEXT,
        is_folder INTEGER NOT NULL,
        mime      TEXT NOT NULL,
        md5       TEXT,
        size      INTEGER,
        version   INTEGER,
        modified  TEXT,
        trashed   INTEGER NOT NULL DEFAULT 0,
        app_uid   TEXT,
        device    TEXT
    );
    CREATE INDEX remote_items_parent ON remote_items(parent_id);
    CREATE TABLE local_cache (
        path     TEXT PRIMARY KEY,
        size     INTEGER NOT NULL,
        mtime_ns INTEGER NOT NULL,
        sha256   TEXT NOT NULL,
        md5      TEXT NOT NULL
    );
    CREATE TABLE local_moves (
        seq       INTEGER PRIMARY KEY AUTOINCREMENT,
        from_path TEXT NOT NULL,
        to_path   TEXT NOT NULL,
        at        TEXT NOT NULL
    );
    CREATE TABLE pending_ops (
        op_id      TEXT PRIMARY KEY,
        kind       TEXT NOT NULL,
        path       TEXT NOT NULL,
        remote_id  TEXT,
        uid        TEXT,
        attempts   INTEGER NOT NULL DEFAULT 0,
        last_error TEXT,
        created_at TEXT NOT NULL
    );
    CREATE TABLE conflicts (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        kind        TEXT NOT NULL,
        path        TEXT NOT NULL,
        copy_path   TEXT,
        detail      TEXT,
        device      TEXT,
        created_at  TEXT NOT NULL,
        resolved_at TEXT
    );
    CREATE TABLE tombstones (
        remote_id  TEXT PRIMARY KEY,
        path       TEXT NOT NULL,
        origin     TEXT NOT NULL,
        deleted_at TEXT NOT NULL
    );
    CREATE TABLE sync_log (
        id      INTEGER PRIMARY KEY AUTOINCREMENT,
        at      TEXT NOT NULL,
        level   TEXT NOT NULL,
        message TEXT NOT NULL
    );
    "#,
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub fn open(path: &Path) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&mut conn)?;
    Ok(conn)
}

pub fn open_in_memory() -> Result<Connection> {
    let mut conn = Connection::open_in_memory()?;
    migrate(&mut conn)?;
    Ok(conn)
}

pub fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        bail!(
            "sync.db schema v{current} is newer than this app (v{SCHEMA_VERSION}); \
             please update AwayEZNotepad"
        );
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)
            .with_context(|| format!("migration to v{}", i + 1))?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

// ---------------------------------------------------------------- meta

pub mod keys {
    pub const ROOT_FOLDER_ID: &str = "root_folder_id";
    pub const PAGE_TOKEN: &str = "page_token";
    pub const ACCOUNT_EMAIL: &str = "account_email";
    pub const LAST_SYNC_AT: &str = "last_sync_at";
    pub const NOTES_DIR: &str = "notes_dir";
}

pub fn get_meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn delete_meta(conn: &Connection, key: &str) -> Result<()> {
    conn.execute("DELETE FROM meta WHERE key = ?1", [key])?;
    Ok(())
}

// ---------------------------------------------------------------- entries

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Folder => "folder",
        }
    }
    fn parse(s: &str) -> Kind {
        if s == "folder" {
            Kind::Folder
        } else {
            Kind::File
        }
    }
}

/// A synced item: the local path, the Drive id, and the *base* state both
/// sides agreed on at the last successful sync.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub uid: String,
    pub kind: Kind,
    pub local_path: RelPath,
    pub remote_id: String,
    pub base_parent_id: String,
    pub base_name: String,
    pub base_sha256: Option<String>,
    pub base_md5: Option<String>,
    pub base_size: Option<i64>,
    pub remote_version: Option<i64>,
    pub remote_modified: Option<String>,
    pub last_synced_at: String,
}

fn entry_from_row(r: &Row) -> rusqlite::Result<Entry> {
    let path: String = r.get("local_path")?;
    Ok(Entry {
        uid: r.get("uid")?,
        kind: Kind::parse(&r.get::<_, String>("kind")?),
        local_path: RelPath::parse(&path).unwrap_or_else(|| RelPath::parse("_invalid_").unwrap()),
        remote_id: r.get("remote_id")?,
        base_parent_id: r.get("base_parent_id")?,
        base_name: r.get("base_name")?,
        base_sha256: r.get("base_sha256")?,
        base_md5: r.get("base_md5")?,
        base_size: r.get("base_size")?,
        remote_version: r.get("remote_version")?,
        remote_modified: r.get("remote_modified")?,
        last_synced_at: r.get("last_synced_at")?,
    })
}

pub fn all_entries(conn: &Connection) -> Result<Vec<Entry>> {
    let mut st = conn.prepare("SELECT * FROM entries")?;
    let rows = st.query_map([], entry_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn entry_by_uid(conn: &Connection, uid: &str) -> Result<Option<Entry>> {
    Ok(conn
        .query_row(
            "SELECT * FROM entries WHERE uid = ?1",
            [uid],
            entry_from_row,
        )
        .optional()?)
}

pub fn entry_by_remote(conn: &Connection, remote_id: &str) -> Result<Option<Entry>> {
    Ok(conn
        .query_row(
            "SELECT * FROM entries WHERE remote_id = ?1",
            [remote_id],
            entry_from_row,
        )
        .optional()?)
}

/// Case-insensitive lookup by local path.
pub fn entry_by_path(conn: &Connection, path: &RelPath) -> Result<Option<Entry>> {
    let key = path.key();
    Ok(all_entries(conn)?
        .into_iter()
        .find(|e| e.local_path.key() == key))
}

pub fn upsert_entry(conn: &Connection, e: &Entry) -> Result<()> {
    conn.execute(
        "INSERT INTO entries(uid, kind, local_path, remote_id, base_parent_id, base_name,
            base_sha256, base_md5, base_size, remote_version, remote_modified, last_synced_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
         ON CONFLICT(uid) DO UPDATE SET kind=excluded.kind, local_path=excluded.local_path,
            remote_id=excluded.remote_id, base_parent_id=excluded.base_parent_id,
            base_name=excluded.base_name, base_sha256=excluded.base_sha256,
            base_md5=excluded.base_md5, base_size=excluded.base_size,
            remote_version=excluded.remote_version, remote_modified=excluded.remote_modified,
            last_synced_at=excluded.last_synced_at",
        params![
            e.uid,
            e.kind.as_str(),
            e.local_path.as_str(),
            e.remote_id,
            e.base_parent_id,
            e.base_name,
            e.base_sha256,
            e.base_md5,
            e.base_size,
            e.remote_version,
            e.remote_modified,
            e.last_synced_at
        ],
    )?;
    Ok(())
}

pub fn delete_entry(conn: &Connection, uid: &str) -> Result<()> {
    conn.execute("DELETE FROM entries WHERE uid = ?1", [uid])?;
    Ok(())
}

/// Rewrite `local_path` of `from` and everything below it to `to`.
pub fn rebase_local_paths(conn: &Connection, from: &RelPath, to: &RelPath) -> Result<usize> {
    let mut n = 0;
    for e in all_entries(conn)? {
        if let Some(new) = e.local_path.rebase(from, to) {
            conn.execute(
                "UPDATE entries SET local_path = ?1 WHERE uid = ?2",
                params![new.as_str(), e.uid],
            )?;
            n += 1;
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------- remote mirror

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteItem {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub is_folder: bool,
    pub mime: String,
    pub md5: Option<String>,
    pub size: Option<i64>,
    pub version: Option<i64>,
    pub modified: Option<String>,
    pub trashed: bool,
    pub app_uid: Option<String>,
    pub device: Option<String>,
}

fn remote_from_row(r: &Row) -> rusqlite::Result<RemoteItem> {
    Ok(RemoteItem {
        id: r.get("id")?,
        name: r.get("name")?,
        parent_id: r.get("parent_id")?,
        is_folder: r.get::<_, i64>("is_folder")? != 0,
        mime: r.get("mime")?,
        md5: r.get("md5")?,
        size: r.get("size")?,
        version: r.get("version")?,
        modified: r.get("modified")?,
        trashed: r.get::<_, i64>("trashed")? != 0,
        app_uid: r.get("app_uid")?,
        device: r.get("device")?,
    })
}

pub fn all_remote_items(conn: &Connection) -> Result<Vec<RemoteItem>> {
    let mut st = conn.prepare("SELECT * FROM remote_items")?;
    let rows = st.query_map([], remote_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn remote_item(conn: &Connection, id: &str) -> Result<Option<RemoteItem>> {
    Ok(conn
        .query_row(
            "SELECT * FROM remote_items WHERE id = ?1",
            [id],
            remote_from_row,
        )
        .optional()?)
}

pub fn upsert_remote_item(conn: &Connection, it: &RemoteItem) -> Result<()> {
    conn.execute(
        "INSERT INTO remote_items(id,name,parent_id,is_folder,mime,md5,size,version,modified,trashed,app_uid,device)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, parent_id=excluded.parent_id,
           is_folder=excluded.is_folder, mime=excluded.mime, md5=excluded.md5, size=excluded.size,
           version=excluded.version, modified=excluded.modified, trashed=excluded.trashed,
           app_uid=excluded.app_uid, device=excluded.device",
        params![
            it.id,
            it.name,
            it.parent_id,
            it.is_folder as i64,
            it.mime,
            it.md5,
            it.size,
            it.version,
            it.modified,
            it.trashed as i64,
            it.app_uid,
            it.device
        ],
    )?;
    Ok(())
}

pub fn delete_remote_item(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM remote_items WHERE id = ?1", [id])?;
    Ok(())
}

pub fn clear_remote_items(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM remote_items", [])?;
    Ok(())
}

// ---------------------------------------------------------------- local hash cache

#[derive(Clone, Debug)]
pub struct CachedHash {
    pub size: i64,
    pub mtime_ns: i64,
    pub sha256: String,
    pub md5: String,
}

pub fn load_local_cache(
    conn: &Connection,
) -> Result<std::collections::HashMap<String, CachedHash>> {
    let mut st = conn.prepare("SELECT path, size, mtime_ns, sha256, md5 FROM local_cache")?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            CachedHash {
                size: r.get(1)?,
                mtime_ns: r.get(2)?,
                sha256: r.get(3)?,
                md5: r.get(4)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn replace_local_cache(tx: &Transaction, items: &[(String, CachedHash)]) -> Result<()> {
    tx.execute("DELETE FROM local_cache", [])?;
    let mut st = tx.prepare(
        "INSERT OR REPLACE INTO local_cache(path,size,mtime_ns,sha256,md5) VALUES (?1,?2,?3,?4,?5)",
    )?;
    for (p, c) in items {
        st.execute(params![p, c.size, c.mtime_ns, c.sha256, c.md5])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- move journal

pub fn record_local_move(conn: &Connection, from: &RelPath, to: &RelPath) -> Result<()> {
    conn.execute(
        "INSERT INTO local_moves(from_path, to_path, at) VALUES (?1, ?2, ?3)",
        params![from.as_str(), to.as_str(), crate::utils::now_rfc3339()],
    )?;
    Ok(())
}

/// Apply and clear the move journal: rewrites `entries.local_path`.
pub fn apply_local_moves(conn: &mut Connection) -> Result<usize> {
    let tx = conn.transaction()?;
    let moves: Vec<(i64, String, String)> = {
        let mut st = tx.prepare("SELECT seq, from_path, to_path FROM local_moves ORDER BY seq")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    for (_, from, to) in &moves {
        if let (Some(f), Some(t)) = (RelPath::parse(from), RelPath::parse(to)) {
            rebase_local_paths(&tx, &f, &t)?;
        }
    }
    tx.execute("DELETE FROM local_moves", [])?;
    tx.commit()?;
    Ok(moves.len())
}

// ---------------------------------------------------------------- pending ops

#[derive(Clone, Debug, PartialEq)]
pub struct PendingOp {
    pub op_id: String,
    pub kind: String,
    pub path: String,
    pub remote_id: Option<String>,
    pub uid: Option<String>,
    pub attempts: i64,
    pub last_error: Option<String>,
}

pub fn pending_ops(conn: &Connection) -> Result<Vec<PendingOp>> {
    let mut st = conn.prepare(
        "SELECT op_id, kind, path, remote_id, uid, attempts, last_error FROM pending_ops ORDER BY created_at",
    )?;
    let rows = st.query_map([], |r| {
        Ok(PendingOp {
            op_id: r.get(0)?,
            kind: r.get(1)?,
            path: r.get(2)?,
            remote_id: r.get(3)?,
            uid: r.get(4)?,
            attempts: r.get(5)?,
            last_error: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn insert_pending_op(conn: &Connection, op: &PendingOp) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO pending_ops(op_id, kind, path, remote_id, uid, attempts, last_error, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            op.op_id,
            op.kind,
            op.path,
            op.remote_id,
            op.uid,
            op.attempts,
            op.last_error,
            crate::utils::now_rfc3339()
        ],
    )?;
    Ok(())
}

pub fn mark_pending_failed(conn: &Connection, op_id: &str, err: &str) -> Result<()> {
    conn.execute(
        "UPDATE pending_ops SET attempts = attempts + 1, last_error = ?2 WHERE op_id = ?1",
        params![op_id, err],
    )?;
    Ok(())
}

pub fn delete_pending_op(conn: &Connection, op_id: &str) -> Result<()> {
    conn.execute("DELETE FROM pending_ops WHERE op_id = ?1", [op_id])?;
    Ok(())
}

// ---------------------------------------------------------------- conflicts

#[derive(Clone, Debug, PartialEq)]
pub struct ConflictRecord {
    pub id: i64,
    pub kind: String,
    pub path: String,
    pub copy_path: Option<String>,
    pub detail: Option<String>,
    pub device: Option<String>,
    pub created_at: String,
}

pub fn add_conflict(
    conn: &Connection,
    kind: &str,
    path: &RelPath,
    copy_path: Option<&RelPath>,
    detail: &str,
    device: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO conflicts(kind, path, copy_path, detail, device, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            kind,
            path.as_str(),
            copy_path.map(|p| p.as_str().to_string()),
            detail,
            device,
            crate::utils::now_rfc3339()
        ],
    )?;
    Ok(())
}

pub fn open_conflicts(conn: &Connection) -> Result<Vec<ConflictRecord>> {
    let mut st = conn.prepare(
        "SELECT id, kind, path, copy_path, detail, device, created_at FROM conflicts
         WHERE resolved_at IS NULL ORDER BY id DESC",
    )?;
    let rows = st.query_map([], |r| {
        Ok(ConflictRecord {
            id: r.get(0)?,
            kind: r.get(1)?,
            path: r.get(2)?,
            copy_path: r.get(3)?,
            detail: r.get(4)?,
            device: r.get(5)?,
            created_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn resolve_conflict(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "UPDATE conflicts SET resolved_at = ?2 WHERE id = ?1",
        params![id, crate::utils::now_rfc3339()],
    )?;
    Ok(())
}

// ---------------------------------------------------------------- tombstones & log

pub fn add_tombstone(
    conn: &Connection,
    remote_id: &str,
    path: &RelPath,
    origin: &str,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO tombstones(remote_id, path, origin, deleted_at) VALUES (?1,?2,?3,?4)",
        params![remote_id, path.as_str(), origin, crate::utils::now_rfc3339()],
    )?;
    Ok(())
}

pub fn is_tombstoned(conn: &Connection, remote_id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM tombstones WHERE remote_id = ?1",
            [remote_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Forget tombstones older than `days`.
pub fn prune_tombstones(conn: &Connection, days: i64) -> Result<()> {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(days))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    conn.execute("DELETE FROM tombstones WHERE deleted_at < ?1", [cutoff])?;
    Ok(())
}

pub fn log(conn: &Connection, level: &str, message: &str) {
    let _ = conn.execute(
        "INSERT INTO sync_log(at, level, message) VALUES (?1, ?2, ?3)",
        params![crate::utils::now_rfc3339(), level, message],
    );
    let _ = conn.execute(
        "DELETE FROM sync_log WHERE id <= (SELECT MAX(id) - 500 FROM sync_log)",
        [],
    );
}

pub fn recent_log(conn: &Connection, limit: usize) -> Result<Vec<(String, String, String)>> {
    let mut st =
        conn.prepare("SELECT at, level, message FROM sync_log ORDER BY id DESC LIMIT ?1")?;
    let rows = st.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Forget everything that ties local files to a Drive account: entries,
/// mirror, page token, root id, pending ops. Local notes are untouched; the
/// next sync merges them with the (new) remote folder.
pub fn reset_remote_mapping(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(
        "DELETE FROM entries; DELETE FROM remote_items; DELETE FROM pending_ops;
         DELETE FROM tombstones; DELETE FROM local_moves;",
    )?;
    for k in [keys::ROOT_FOLDER_ID, keys::PAGE_TOKEN, keys::LAST_SYNC_AT] {
        tx.execute("DELETE FROM meta WHERE key = ?1", [k])?;
    }
    tx.commit()?;
    Ok(())
}

/// [`crate::notes::manager::MoveJournal`] backed by the sync database.
pub struct DbMoveJournal {
    conn: std::sync::Mutex<Connection>,
}

impl DbMoveJournal {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            conn: std::sync::Mutex::new(open(path)?),
        })
    }
}

impl crate::notes::manager::MoveJournal for DbMoveJournal {
    fn record_move(&self, from: &RelPath, to: &RelPath) {
        if let Err(e) = record_local_move(&self.conn.lock().unwrap(), from, to) {
            log::warn!("failed to journal move {from} -> {to}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(uid: &str, path: &str, rid: &str) -> Entry {
        Entry {
            uid: uid.into(),
            kind: Kind::File,
            local_path: RelPath::parse(path).unwrap(),
            remote_id: rid.into(),
            base_parent_id: "root".into(),
            base_name: path.rsplit('/').next().unwrap().into(),
            base_sha256: Some("s".into()),
            base_md5: Some("m".into()),
            base_size: Some(1),
            remote_version: Some(1),
            remote_modified: None,
            last_synced_at: "t".into(),
        }
    }

    #[test]
    fn migrate_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sync.db");
        drop(open(&p).unwrap());
        let conn = open(&p).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
    }

    #[test]
    fn rejects_newer_schema() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        assert!(migrate(&mut conn).is_err());
    }

    #[test]
    fn move_journal_rebases_entries() {
        let mut conn = open_in_memory().unwrap();
        upsert_entry(&conn, &entry("1", "A/x.txt", "r1")).unwrap();
        upsert_entry(&conn, &entry("2", "A/B/y.txt", "r2")).unwrap();
        upsert_entry(&conn, &entry("3", "AA/z.txt", "r3")).unwrap();
        record_local_move(
            &conn,
            &RelPath::parse("A").unwrap(),
            &RelPath::parse("C/A2").unwrap(),
        )
        .unwrap();
        assert_eq!(apply_local_moves(&mut conn).unwrap(), 1);
        assert_eq!(
            entry_by_uid(&conn, "1")
                .unwrap()
                .unwrap()
                .local_path
                .as_str(),
            "C/A2/x.txt"
        );
        assert_eq!(
            entry_by_uid(&conn, "2")
                .unwrap()
                .unwrap()
                .local_path
                .as_str(),
            "C/A2/B/y.txt"
        );
        assert_eq!(
            entry_by_uid(&conn, "3")
                .unwrap()
                .unwrap()
                .local_path
                .as_str(),
            "AA/z.txt"
        );
    }

    #[test]
    fn meta_and_reset() {
        let mut conn = open_in_memory().unwrap();
        set_meta(&conn, keys::PAGE_TOKEN, "5").unwrap();
        set_meta(&conn, keys::PAGE_TOKEN, "6").unwrap();
        set_meta(&conn, keys::ACCOUNT_EMAIL, "a@b").unwrap();
        assert_eq!(
            get_meta(&conn, keys::PAGE_TOKEN).unwrap().as_deref(),
            Some("6")
        );
        upsert_entry(&conn, &entry("1", "x.txt", "r1")).unwrap();
        reset_remote_mapping(&mut conn).unwrap();
        assert!(all_entries(&conn).unwrap().is_empty());
        assert!(get_meta(&conn, keys::PAGE_TOKEN).unwrap().is_none());
        assert_eq!(
            get_meta(&conn, keys::ACCOUNT_EMAIL).unwrap().as_deref(),
            Some("a@b")
        );
    }
}

//! Persistent operation queue (`pending_ops`).
//!
//! The engine is state-based: what needs syncing is derived from comparing
//! the local folder, the Drive mirror and the base state, all of which are
//! persisted, so offline edits survive restarts without a separate journal.
//! The queue complements this for operations *in flight*: every remote
//! write is recorded before it is sent and removed in the same transaction
//! that records its result. After a crash, leftover `create_*` rows carry
//! the pre-generated Drive id, so recovery can tell whether the create
//! reached Drive (link it) or not (drop the row, re-plan) without ever
//! creating duplicates.

use super::database::{self, PendingOp};
use rusqlite::Connection;

/// Pending operations, for display in the sync status panel.
pub fn snapshot(conn: &Connection) -> Vec<PendingOp> {
    database::pending_ops(conn).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_roundtrip() {
        let conn = database::open_in_memory().unwrap();
        let op = PendingOp {
            op_id: "1".into(),
            kind: "create_file".into(),
            path: "a.txt".into(),
            remote_id: Some("rid".into()),
            uid: Some("u".into()),
            attempts: 0,
            last_error: None,
        };
        database::insert_pending_op(&conn, &op).unwrap();
        database::mark_pending_failed(&conn, "1", "boom").unwrap();
        let s = snapshot(&conn);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].attempts, 1);
        database::delete_pending_op(&conn, "1").unwrap();
        assert!(snapshot(&conn).is_empty());
    }
}

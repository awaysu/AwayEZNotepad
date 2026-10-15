//! Pure three-way reconciliation.
//!
//! Inputs: the *base* (`entries`: what both sides agreed on at the last
//! sync), the current local snapshot and the current remote tree (mirror of
//! Drive). Output: an ordered list of [`Action`]s. The planner never touches
//! disk or network, which makes every sync rule unit-testable.
//!
//! Key rules (see docs/SYNC_DESIGN.md):
//! - Identity is the Drive file id, never the path.
//! - A side "changed" iff its content hash differs from the base hash.
//! - Changed on both sides with different content ⇒ conflict, keep both.
//! - Deleted on one side + modified on the other ⇒ conflict, the modified
//!   version wins and is restored/re-uploaded; nothing is lost.
//! - Only unmodified items are ever deleted, and local deletions go to a
//!   trash folder, remote deletions to the Drive trash.

use super::database::{Entry, Kind, RemoteItem};
use super::local_scan::{LocalItem, LocalSnapshot};
use crate::notes::paths::{RelPath, numbered_variant, sanitize_name};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct RemoteNode {
    pub item: RemoteItem,
    /// Path relative to the app root folder, built from sanitized names.
    pub path: RelPath,
}

/// Present (not trashed, reachable from the root, supported type) remote items.
#[derive(Clone, Debug, Default)]
pub struct RemoteTree {
    pub root_id: String,
    pub nodes: HashMap<String, RemoteNode>,
    children: HashMap<String, Vec<String>>,
}

impl RemoteTree {
    pub fn build(root_id: &str, items: &[RemoteItem]) -> RemoteTree {
        let by_id: HashMap<&str, &RemoteItem> = items
            .iter()
            .filter(|i| i.id != root_id)
            .map(|i| (i.id.as_str(), i))
            .collect();
        let supported = |i: &RemoteItem| {
            !i.trashed && (i.is_folder || !i.mime.starts_with("application/vnd.google-apps."))
        };
        let mut memo: HashMap<String, Option<RelPath>> = HashMap::new();
        fn path_of(
            id: &str,
            root_id: &str,
            by_id: &HashMap<&str, &RemoteItem>,
            supported: &dyn Fn(&RemoteItem) -> bool,
            memo: &mut HashMap<String, Option<RelPath>>,
            depth: usize,
        ) -> Option<RelPath> {
            if let Some(p) = memo.get(id) {
                return p.clone();
            }
            let result = (|| {
                if depth > 128 {
                    return None; // cycle guard
                }
                let it = by_id.get(id)?;
                if !supported(it) {
                    return None;
                }
                let parent = it.parent_id.as_deref()?;
                let name = sanitize_name(&it.name);
                if parent == root_id {
                    return RelPath::from_name(&name).or_else(|| RelPath::parse(&name));
                }
                let pitem = by_id.get(parent)?;
                if !pitem.is_folder {
                    return None;
                }
                let pp = path_of(parent, root_id, by_id, supported, memo, depth + 1)?;
                Some(pp.join(&name))
            })();
            memo.insert(id.to_string(), result.clone());
            result
        }
        let mut nodes = HashMap::new();
        let mut children: HashMap<String, Vec<String>> = HashMap::new();
        for it in items.iter().filter(|i| i.id != root_id) {
            if let Some(path) = path_of(&it.id, root_id, &by_id, &supported, &mut memo, 0) {
                if let Some(p) = &it.parent_id {
                    children.entry(p.clone()).or_default().push(it.id.clone());
                }
                nodes.insert(
                    it.id.clone(),
                    RemoteNode {
                        item: it.clone(),
                        path,
                    },
                );
            }
        }
        RemoteTree {
            root_id: root_id.to_string(),
            nodes,
            children,
        }
    }

    pub fn get(&self, id: &str) -> Option<&RemoteNode> {
        self.nodes.get(id)
    }

    /// All present descendants of a folder.
    pub fn descendants(&self, id: &str) -> Vec<&RemoteNode> {
        let mut out = Vec::new();
        let mut stack = vec![id.to_string()];
        while let Some(cur) = stack.pop() {
            if let Some(kids) = self.children.get(&cur) {
                for k in kids {
                    if let Some(n) = self.nodes.get(k) {
                        out.push(n);
                        if n.item.is_folder {
                            stack.push(k.clone());
                        }
                    }
                }
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    /// Pair an untracked local item with an identical untracked remote item.
    Link,
    /// Both sides already agree; refresh the base.
    Rebase,
    /// Drop the entry (both deleted, or a delete/modify conflict).
    Forget,
    CreateLocalFolder,
    CreateRemoteFolder,
    MoveLocal,
    MoveRemote,
    Download,
    Upload,
    PullContent,
    PushContent,
    /// Save the remote version as a `_conflict_` copy next to the local file.
    ConflictCopy,
    TrashRemote,
    DeleteLocal,
}

impl Op {
    /// Operations that change Google Drive (counted as "pending" offline).
    pub fn is_remote_write(self) -> bool {
        matches!(
            self,
            Op::CreateRemoteFolder
                | Op::MoveRemote
                | Op::Upload
                | Op::PushContent
                | Op::TrashRemote
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConflictKind {
    /// Both sides edited the same file.
    EditEdit,
    /// Deleted locally, edited remotely → remote version restored.
    DeletedLocallyEditedRemotely,
    /// Edited locally, deleted remotely → local version re-uploaded.
    EditedLocallyDeletedRemotely,
    /// Both sides renamed/moved differently → local name kept.
    RenameRename,
    /// First sync: same path on both sides with different content.
    FirstSync,
}

impl ConflictKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ConflictKind::EditEdit => "edit_edit",
            ConflictKind::DeletedLocallyEditedRemotely => "delete_local_edit_remote",
            ConflictKind::EditedLocallyDeletedRemotely => "edit_local_delete_remote",
            ConflictKind::RenameRename => "rename_rename",
            ConflictKind::FirstSync => "first_sync",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Action {
    pub op: Op,
    /// Local path the action is about (the *target* path for moves/downloads).
    pub path: RelPath,
    pub uid: Option<String>,
    pub remote_id: Option<String>,
    pub is_folder: bool,
    pub conflict: Option<ConflictKind>,
}

impl Action {
    fn new(op: Op, path: &RelPath) -> Self {
        Action {
            op,
            path: path.clone(),
            uid: None,
            remote_id: None,
            is_folder: false,
            conflict: None,
        }
    }
    fn uid(mut self, e: &Entry) -> Self {
        self.uid = Some(e.uid.clone());
        self.remote_id = Some(e.remote_id.clone());
        self.is_folder = e.kind == Kind::Folder;
        self
    }
    fn remote(mut self, id: &str, is_folder: bool) -> Self {
        self.remote_id = Some(id.to_string());
        self.is_folder = is_folder;
        self
    }
    fn folder(mut self, f: bool) -> Self {
        self.is_folder = f;
        self
    }
    fn conflict(mut self, c: ConflictKind) -> Self {
        self.conflict = Some(c);
        self
    }

    /// Stable identity used to skip actions that already failed this cycle.
    pub fn key(&self) -> String {
        format!(
            "{:?}|{}|{}|{}",
            self.op,
            self.path.key(),
            self.uid.as_deref().unwrap_or(""),
            self.remote_id.as_deref().unwrap_or("")
        )
    }

    fn sort_key(&self) -> (u8, i64, String) {
        let depth = self.path.depth() as i64;
        let (phase, d) = match self.op {
            Op::Link | Op::Rebase | Op::Forget => (0, depth),
            Op::CreateLocalFolder | Op::CreateRemoteFolder => (1, depth),
            Op::MoveLocal | Op::MoveRemote => (2, depth),
            Op::Download | Op::Upload | Op::PullContent | Op::PushContent | Op::ConflictCopy => {
                (3, depth)
            }
            Op::TrashRemote | Op::DeleteLocal if !self.is_folder => (4, depth),
            Op::TrashRemote | Op::DeleteLocal => (5, -depth),
        };
        (phase, d, self.path.key())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub actions: Vec<Action>,
    pub local_file_deletes: usize,
    pub remote_file_trashes: usize,
    pub tracked_files: usize,
    pub notices: Vec<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }
    pub fn remote_writes(&self) -> usize {
        self.actions
            .iter()
            .filter(|a| a.op.is_remote_write())
            .count()
    }
}

pub fn plan(entries: &[Entry], local: &LocalSnapshot, remote: &RemoteTree) -> Plan {
    let root_id = remote.root_id.as_str();
    let mut out = Plan {
        tracked_files: entries.iter().filter(|e| e.kind == Kind::File).count(),
        ..Default::default()
    };
    let folder_entry_by_key: HashMap<String, &Entry> = entries
        .iter()
        .filter(|e| e.kind == Kind::Folder)
        .map(|e| (e.local_path.key(), e))
        .collect();
    let entry_by_remote: HashMap<&str, &Entry> =
        entries.iter().map(|e| (e.remote_id.as_str(), e)).collect();
    let tracked_remote: HashSet<&str> = entries.iter().map(|e| e.remote_id.as_str()).collect();

    // Remote id of the folder containing `p` locally (root when top-level).
    let local_parent_id = |p: &RelPath| -> Option<String> {
        match p.parent() {
            None => Some(root_id.to_string()),
            Some(pp) => folder_entry_by_key
                .get(&pp.key())
                .map(|e| e.remote_id.clone()),
        }
    };
    let mut assigned: HashMap<String, RelPath> = HashMap::new();
    // Local directory that corresponds to remote folder `id` (Some(None) = root).
    let local_dir_for =
        |id: Option<&str>, assigned: &HashMap<String, RelPath>| -> Option<Option<RelPath>> {
            let id = id?;
            if id == root_id {
                return Some(None);
            }
            if let Some(e) = entry_by_remote.get(id) {
                return Some(Some(e.local_path.clone()));
            }
            assigned.get(id).map(|p| Some(p.clone()))
        };

    let mut claimed_local: HashSet<String> = HashSet::new();
    let mut planned_trash: HashSet<String> = HashSet::new();
    let mut planned_local_delete: HashSet<String> = HashSet::new();
    let mut actions: Vec<Action> = Vec::new();

    let moves = |e: &Entry,
                 l: &LocalItem,
                 r: &RemoteNode,
                 assigned: &HashMap<String, RelPath>,
                 actions: &mut Vec<Action>| {
        let lp = local_parent_id(&l.path);
        let local_moved =
            lp.as_deref() != Some(e.base_parent_id.as_str()) || l.path.file_name() != e.base_name;
        let remote_moved = r.item.parent_id.as_deref() != Some(e.base_parent_id.as_str())
            || r.item.name != e.base_name;
        let remote_target = local_dir_for(r.item.parent_id.as_deref(), assigned)
            .map(|d| RelPath::child_of(d.as_ref(), &sanitize_name(&r.item.name)));
        match (local_moved, remote_moved) {
            (true, false) => actions.push(Action::new(Op::MoveRemote, &l.path).uid(e)),
            (false, true) => {
                if let Some(t) = remote_target
                    && t != l.path
                {
                    actions.push(Action::new(Op::MoveLocal, &t).uid(e));
                }
            }
            (true, true) => {
                if remote_target.as_ref().map(|t| t.key()) == Some(l.path.key()) {
                    actions.push(Action::new(Op::Rebase, &l.path).uid(e));
                } else {
                    actions.push(
                        Action::new(Op::MoveRemote, &l.path)
                            .uid(e)
                            .conflict(ConflictKind::RenameRename),
                    );
                }
            }
            (false, false) => {}
        }
    };

    // ---------------------------------------------------------- tracked files
    for e in entries.iter().filter(|e| e.kind == Kind::File) {
        let l = local.get(&e.local_path).filter(|l| !l.is_dir);
        if let Some(l) = l {
            claimed_local.insert(l.path.key());
        }
        let r = remote.get(&e.remote_id).filter(|n| !n.item.is_folder);
        let l_changed = |l: &LocalItem| !l.too_large && Some(&l.sha256) != e.base_sha256.as_ref();
        let r_changed = |r: &RemoteNode| match (&r.item.md5, &e.base_md5) {
            (Some(a), Some(b)) => a != b,
            _ => r.item.version != e.remote_version,
        };
        match (l, r) {
            (None, None) => actions.push(Action::new(Op::Forget, &e.local_path).uid(e)),
            (None, Some(r)) => {
                if r_changed(r) {
                    actions.push(
                        Action::new(Op::Forget, &r.path)
                            .uid(e)
                            .conflict(ConflictKind::DeletedLocallyEditedRemotely),
                    );
                } else {
                    planned_trash.insert(e.remote_id.clone());
                    out.remote_file_trashes += 1;
                    actions.push(Action::new(Op::TrashRemote, &e.local_path).uid(e));
                }
            }
            (Some(l), None) => {
                if l_changed(l) {
                    actions.push(
                        Action::new(Op::Forget, &l.path)
                            .uid(e)
                            .conflict(ConflictKind::EditedLocallyDeletedRemotely),
                    );
                } else {
                    planned_local_delete.insert(e.uid.clone());
                    out.local_file_deletes += 1;
                    actions.push(Action::new(Op::DeleteLocal, &l.path).uid(e));
                }
            }
            (Some(l), Some(r)) => {
                moves(e, l, r, &assigned, &mut actions);
                match (l_changed(l), r_changed(r)) {
                    (false, false) => {}
                    (true, false) => actions.push(Action::new(Op::PushContent, &l.path).uid(e)),
                    (false, true) => {
                        if l.too_large {
                            out.notices.push(format!("{} is too large to sync", l.path));
                        } else {
                            actions.push(Action::new(Op::PullContent, &l.path).uid(e));
                        }
                    }
                    (true, true) => {
                        if r.item.md5.as_deref() == Some(l.md5.as_str()) {
                            actions.push(Action::new(Op::Rebase, &l.path).uid(e));
                        } else {
                            actions.push(
                                Action::new(Op::ConflictCopy, &l.path)
                                    .uid(e)
                                    .conflict(ConflictKind::EditEdit),
                            );
                        }
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------- tracked folders
    // Deepest first so a parent's decision can rely on its children's.
    let mut folders: Vec<&Entry> = entries.iter().filter(|e| e.kind == Kind::Folder).collect();
    folders.sort_by_key(|e| std::cmp::Reverse(e.local_path.depth()));
    let mut forgotten_folders: HashSet<String> = HashSet::new();
    for e in folders {
        let l = local.get(&e.local_path).filter(|l| l.is_dir);
        if let Some(l) = l {
            claimed_local.insert(l.path.key());
        }
        let r = remote.get(&e.remote_id).filter(|n| n.item.is_folder);
        match (l, r) {
            (None, None) => actions.push(Action::new(Op::Forget, &e.local_path).uid(e)),
            (None, Some(_)) => {
                // Trash the remote folder only if everything inside it is
                // being trashed too; otherwise re-create it locally.
                let keep = remote.descendants(&e.remote_id).iter().any(|n| {
                    if n.item.is_folder {
                        match entry_by_remote.get(n.item.id.as_str()) {
                            Some(fe) => {
                                local.get(&fe.local_path).is_some_and(|l| l.is_dir)
                                    || forgotten_folders.contains(&fe.uid)
                            }
                            None => true,
                        }
                    } else {
                        !planned_trash.contains(&n.item.id)
                    }
                });
                if keep {
                    forgotten_folders.insert(e.uid.clone());
                    actions.push(Action::new(Op::Forget, &e.local_path).uid(e));
                } else {
                    planned_trash.insert(e.remote_id.clone());
                    actions.push(Action::new(Op::TrashRemote, &e.local_path).uid(e));
                }
            }
            (Some(l), None) => {
                let keep = local.items.values().any(|d| {
                    if d.path.key() == l.path.key() || !d.path.is_within(&l.path) {
                        return false;
                    }
                    if d.is_dir {
                        match folder_entry_by_key.get(&d.path.key()) {
                            Some(fe) => {
                                remote.get(&fe.remote_id).is_some()
                                    || forgotten_folders.contains(&fe.uid)
                            }
                            None => true,
                        }
                    } else {
                        !entries.iter().any(|fe| {
                            fe.kind == Kind::File
                                && fe.local_path.key() == d.path.key()
                                && planned_local_delete.contains(&fe.uid)
                        })
                    }
                });
                if keep {
                    forgotten_folders.insert(e.uid.clone());
                    actions.push(Action::new(Op::Forget, &e.local_path).uid(e));
                } else {
                    actions.push(Action::new(Op::DeleteLocal, &e.local_path).uid(e));
                }
            }
            (Some(l), Some(r)) => moves(e, l, r, &assigned, &mut actions),
        }
    }

    // ---------------------------------------------------------- untracked remote
    let mut taken: HashSet<String> = claimed_local.clone();
    for e in entries {
        taken.insert(e.local_path.key());
    }
    let mut untracked_remote: Vec<&RemoteNode> = remote
        .nodes
        .values()
        .filter(|n| !tracked_remote.contains(n.item.id.as_str()))
        .collect();
    untracked_remote.sort_by(|a, b| {
        (a.path.depth(), a.path.key(), &a.item.id).cmp(&(b.path.depth(), b.path.key(), &b.item.id))
    });
    for n in untracked_remote {
        let Some(dir) = local_dir_for(n.item.parent_id.as_deref(), &assigned) else {
            continue;
        };
        let name = sanitize_name(&n.item.name);
        let mut target = RelPath::child_of(dir.as_ref(), &name);
        if !taken.contains(&target.key())
            && let Some(l) = local.get(&target)
        {
            let same_kind = l.is_dir == n.item.is_folder;
            if same_kind {
                claimed_local.insert(l.path.key());
                taken.insert(l.path.key());
                if n.item.is_folder {
                    assigned.insert(n.item.id.clone(), l.path.clone());
                    actions.push(Action::new(Op::Link, &l.path).remote(&n.item.id, true));
                } else if l.too_large {
                    out.notices.push(format!("{} is too large to sync", l.path));
                } else if n.item.md5.as_deref() == Some(l.md5.as_str()) {
                    actions.push(Action::new(Op::Link, &l.path).remote(&n.item.id, false));
                } else {
                    actions.push(
                        Action::new(Op::ConflictCopy, &l.path)
                            .remote(&n.item.id, false)
                            .conflict(ConflictKind::FirstSync),
                    );
                }
                continue;
            }
        }
        if taken.contains(&target.key()) || local.get(&target).is_some() {
            // Name collision (e.g. two names differing only by case, or a
            // folder/file clash): download under a numbered name; the next
            // pass renames the Drive item to match, so all devices converge.
            let mut i = 2;
            loop {
                let cand = RelPath::child_of(dir.as_ref(), &numbered_variant(&name, i));
                if !taken.contains(&cand.key()) && local.get(&cand).is_none() {
                    target = cand;
                    break;
                }
                i += 1;
            }
        }
        taken.insert(target.key());
        assigned.insert(n.item.id.clone(), target.clone());
        let op = if n.item.is_folder {
            Op::CreateLocalFolder
        } else {
            Op::Download
        };
        actions.push(Action::new(op, &target).remote(&n.item.id, n.item.is_folder));
    }

    // ---------------------------------------------------------- untracked local
    let mut untracked_local: Vec<&LocalItem> = local
        .items
        .values()
        .filter(|l| !claimed_local.contains(&l.path.key()))
        .collect();
    untracked_local.sort_by_key(|l| (l.path.depth(), l.path.key()));
    for l in untracked_local {
        if l.too_large {
            out.notices.push(format!("{} is too large to sync", l.path));
            continue;
        }
        let op = if l.is_dir {
            Op::CreateRemoteFolder
        } else {
            Op::Upload
        };
        actions.push(Action::new(op, &l.path).folder(l.is_dir));
    }

    actions.sort_by_key(|a| a.sort_key());
    out.actions = actions;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::hash_bytes;

    const ROOT: &str = "ROOT";

    fn p(s: &str) -> RelPath {
        RelPath::parse(s).unwrap()
    }

    fn local(items: &[(&str, Option<&str>)]) -> LocalSnapshot {
        let mut snap = LocalSnapshot::default();
        for (path, content) in items {
            let rel = p(path);
            let item = match content {
                Some(c) => {
                    let h = hash_bytes(c.as_bytes());
                    LocalItem {
                        path: rel.clone(),
                        is_dir: false,
                        size: h.size,
                        sha256: h.sha256,
                        md5: h.md5,
                        too_large: false,
                    }
                }
                None => LocalItem {
                    path: rel.clone(),
                    is_dir: true,
                    size: 0,
                    sha256: String::new(),
                    md5: String::new(),
                    too_large: false,
                },
            };
            snap.items.insert(rel.key(), item);
        }
        snap
    }

    fn ritem(id: &str, name: &str, parent: &str, content: Option<&str>) -> RemoteItem {
        RemoteItem {
            id: id.into(),
            name: name.into(),
            parent_id: Some(parent.into()),
            is_folder: content.is_none(),
            mime: if content.is_none() {
                crate::sync::google_drive::FOLDER_MIME.into()
            } else {
                "text/plain".into()
            },
            md5: content.map(|c| hash_bytes(c.as_bytes()).md5),
            size: None,
            version: Some(1),
            modified: None,
            trashed: false,
            app_uid: None,
            device: None,
        }
    }

    fn entry(uid: &str, path: &str, rid: &str, parent: &str, content: Option<&str>) -> Entry {
        let h = content.map(|c| hash_bytes(c.as_bytes()));
        Entry {
            uid: uid.into(),
            kind: if content.is_some() {
                Kind::File
            } else {
                Kind::Folder
            },
            local_path: p(path),
            remote_id: rid.into(),
            base_parent_id: parent.into(),
            base_name: path.rsplit('/').next().unwrap().into(),
            base_sha256: h.as_ref().map(|h| h.sha256.clone()),
            base_md5: h.as_ref().map(|h| h.md5.clone()),
            base_size: None,
            remote_version: Some(1),
            remote_modified: None,
            last_synced_at: String::new(),
        }
    }

    fn ops(plan: &Plan) -> Vec<(Op, String)> {
        plan.actions
            .iter()
            .map(|a| (a.op, a.path.to_string()))
            .collect()
    }

    #[test]
    fn in_sync_is_noop() {
        let e = vec![entry("u1", "a.txt", "r1", ROOT, Some("A"))];
        let l = local(&[("a.txt", Some("A"))]);
        let r = RemoteTree::build(ROOT, &[ritem("r1", "a.txt", ROOT, Some("A"))]);
        assert!(plan(&e, &l, &r).is_empty());
    }

    #[test]
    fn new_local_and_remote_items() {
        let l = local(&[("P", None), ("P/a.txt", Some("A"))]);
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("f", "Q", ROOT, None),
                ritem("b", "b.txt", "f", Some("B")),
            ],
        );
        let got = ops(&plan(&[], &l, &r));
        assert_eq!(
            got,
            vec![
                (Op::CreateRemoteFolder, "P".into()),
                (Op::CreateLocalFolder, "Q".into()),
                (Op::Upload, "P/a.txt".into()),
                (Op::Download, "Q/b.txt".into()),
            ]
        );
    }

    #[test]
    fn one_sided_edits() {
        let e = vec![
            entry("u1", "a.txt", "r1", ROOT, Some("A")),
            entry("u2", "b.txt", "r2", ROOT, Some("B")),
        ];
        let l = local(&[("a.txt", Some("A2")), ("b.txt", Some("B"))]);
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("r1", "a.txt", ROOT, Some("A")),
                ritem("r2", "b.txt", ROOT, Some("B2")),
            ],
        );
        assert_eq!(
            ops(&plan(&e, &l, &r)),
            vec![
                (Op::PushContent, "a.txt".into()),
                (Op::PullContent, "b.txt".into())
            ]
        );
    }

    #[test]
    fn concurrent_edits_conflict_keep_both() {
        let e = vec![entry("u1", "m.txt", "r1", ROOT, Some("base"))];
        let l = local(&[("m.txt", Some("A"))]);
        let r = RemoteTree::build(ROOT, &[ritem("r1", "m.txt", ROOT, Some("B"))]);
        let pl = plan(&e, &l, &r);
        assert_eq!(pl.actions.len(), 1);
        assert_eq!(pl.actions[0].op, Op::ConflictCopy);
        assert_eq!(pl.actions[0].conflict, Some(ConflictKind::EditEdit));
    }

    #[test]
    fn identical_concurrent_edits_are_not_conflicts() {
        let e = vec![entry("u1", "m.txt", "r1", ROOT, Some("base"))];
        let l = local(&[("m.txt", Some("same"))]);
        let r = RemoteTree::build(ROOT, &[ritem("r1", "m.txt", ROOT, Some("same"))]);
        assert_eq!(ops(&plan(&e, &l, &r)), vec![(Op::Rebase, "m.txt".into())]);
    }

    #[test]
    fn deletes_propagate_only_when_unmodified() {
        let e = vec![
            entry("u1", "a.txt", "r1", ROOT, Some("A")),
            entry("u2", "b.txt", "r2", ROOT, Some("B")),
            entry("u3", "c.txt", "r3", ROOT, Some("C")),
            entry("u4", "d.txt", "r4", ROOT, Some("D")),
        ];
        // a: deleted locally, unchanged remotely → trash remote
        // b: deleted remotely, unchanged locally → delete local
        // c: deleted locally, edited remotely → conflict (restore)
        // d: edited locally, deleted remotely → conflict (re-upload)
        let l = local(&[("b.txt", Some("B")), ("d.txt", Some("D2"))]);
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("r1", "a.txt", ROOT, Some("A")),
                ritem("r3", "c.txt", ROOT, Some("C2")),
            ],
        );
        let pl = plan(&e, &l, &r);
        let got: HashSet<_> = pl
            .actions
            .iter()
            .map(|a| (a.op, a.path.to_string(), a.conflict))
            .collect();
        assert!(got.contains(&(Op::TrashRemote, "a.txt".into(), None)));
        assert!(got.contains(&(Op::DeleteLocal, "b.txt".into(), None)));
        assert!(got.contains(&(
            Op::Forget,
            "c.txt".into(),
            Some(ConflictKind::DeletedLocallyEditedRemotely)
        )));
        assert!(got.contains(&(
            Op::Forget,
            "d.txt".into(),
            Some(ConflictKind::EditedLocallyDeletedRemotely)
        )));
        assert_eq!(pl.local_file_deletes, 1);
        assert_eq!(pl.remote_file_trashes, 1);
    }

    #[test]
    fn renames_and_moves_both_ways() {
        let e = vec![
            entry("f", "P", "rf", ROOT, None),
            entry("u1", "a.txt", "r1", ROOT, Some("A")),
            entry("u2", "b.txt", "r2", ROOT, Some("B")),
        ];
        // a.txt moved locally into P; b.txt renamed remotely to c.txt
        let l = local(&[("P", None), ("P/a.txt", Some("A")), ("b.txt", Some("B"))]);
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("rf", "P", ROOT, None),
                ritem("r1", "a.txt", ROOT, Some("A")),
                ritem("r2", "c.txt", ROOT, Some("B")),
            ],
        );
        let mut e2 = e.clone();
        e2[1].local_path = p("P/a.txt"); // journal applied
        let got = ops(&plan(&e2, &l, &r));
        assert_eq!(
            got,
            vec![
                (Op::MoveLocal, "c.txt".into()),
                (Op::MoveRemote, "P/a.txt".into())
            ]
        );
    }

    #[test]
    fn remote_folder_rename_moves_local_folder_only() {
        let e = vec![
            entry("f", "P", "rf", ROOT, None),
            entry("u1", "P/a.txt", "r1", "rf", Some("A")),
        ];
        let l = local(&[("P", None), ("P/a.txt", Some("A"))]);
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("rf", "Projects", ROOT, None),
                ritem("r1", "a.txt", "rf", Some("A")),
            ],
        );
        assert_eq!(
            ops(&plan(&e, &l, &r)),
            vec![(Op::MoveLocal, "Projects".into())]
        );
    }

    #[test]
    fn first_sync_merges_by_content() {
        let l = local(&[("same.txt", Some("X")), ("diff.txt", Some("L"))]);
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("r1", "same.txt", ROOT, Some("X")),
                ritem("r2", "diff.txt", ROOT, Some("R")),
            ],
        );
        let pl = plan(&[], &l, &r);
        let got: Vec<_> = pl.actions.iter().map(|a| (a.op, a.conflict)).collect();
        assert!(got.contains(&(Op::Link, None)));
        assert!(got.contains(&(Op::ConflictCopy, Some(ConflictKind::FirstSync))));
        assert_eq!(pl.actions.len(), 2);
    }

    #[test]
    fn case_collision_downloads_with_numbered_name() {
        let e = vec![entry("u1", "Note.txt", "r1", ROOT, Some("A"))];
        let l = local(&[("Note.txt", Some("A"))]);
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("r1", "Note.txt", ROOT, Some("A")),
                ritem("r2", "note.txt", ROOT, Some("B")),
            ],
        );
        assert_eq!(
            ops(&plan(&e, &l, &r)),
            vec![(Op::Download, "note (2).txt".into())]
        );
    }

    #[test]
    fn invalid_remote_names_are_sanitized() {
        let r = RemoteTree::build(ROOT, &[ritem("r1", "a:b?.txt", ROOT, Some("A"))]);
        assert_eq!(
            ops(&plan(&[], &LocalSnapshot::default(), &r)),
            vec![(Op::Download, "a_b_.txt".into())]
        );
    }

    #[test]
    fn deleted_remote_folder_keeps_locally_modified_children() {
        let e = vec![
            entry("f", "P", "rf", ROOT, None),
            entry("u1", "P/a.txt", "r1", "rf", Some("A")),
            entry("u2", "P/b.txt", "r2", "rf", Some("B")),
        ];
        let l = local(&[
            ("P", None),
            ("P/a.txt", Some("A")),
            ("P/b.txt", Some("B-edited")),
        ]);
        // Folder trashed remotely → whole subtree absent.
        let mut folder = ritem("rf", "P", ROOT, None);
        folder.trashed = true;
        let r = RemoteTree::build(
            ROOT,
            &[
                folder,
                ritem("r1", "a.txt", "rf", Some("A")),
                ritem("r2", "b.txt", "rf", Some("B")),
            ],
        );
        let pl = plan(&e, &l, &r);
        let got: HashSet<_> = pl
            .actions
            .iter()
            .map(|a| (a.op, a.path.to_string()))
            .collect();
        assert!(got.contains(&(Op::DeleteLocal, "P/a.txt".into())));
        assert!(got.contains(&(Op::Forget, "P/b.txt".into())));
        assert!(
            got.contains(&(Op::Forget, "P".into())),
            "folder kept: {got:?}"
        );
        assert!(!got.contains(&(Op::DeleteLocal, "P".into())));
    }

    #[test]
    fn deleted_local_folder_trashes_remote_when_clean() {
        let e = vec![
            entry("f", "P", "rf", ROOT, None),
            entry("u1", "P/a.txt", "r1", "rf", Some("A")),
        ];
        let r = RemoteTree::build(
            ROOT,
            &[
                ritem("rf", "P", ROOT, None),
                ritem("r1", "a.txt", "rf", Some("A")),
            ],
        );
        let got = ops(&plan(&e, &LocalSnapshot::default(), &r));
        assert_eq!(
            got,
            vec![
                (Op::TrashRemote, "P/a.txt".into()),
                (Op::TrashRemote, "P".into())
            ]
        );
        // …but not when someone added a file remotely in the meantime.
        let r2 = RemoteTree::build(
            ROOT,
            &[
                ritem("rf", "P", ROOT, None),
                ritem("r1", "a.txt", "rf", Some("A")),
                ritem("new", "new.txt", "rf", Some("N")),
            ],
        );
        let got2 = ops(&plan(&e, &LocalSnapshot::default(), &r2));
        assert!(got2.contains(&(Op::Forget, "P".into())));
        assert!(got2.contains(&(Op::Download, "P/new.txt".into())));
    }

    #[test]
    fn google_docs_and_outside_items_ignored() {
        let mut doc = ritem("d", "doc", ROOT, Some("x"));
        doc.mime = "application/vnd.google-apps.document".into();
        let outside = ritem("o", "o.txt", "elsewhere", Some("x"));
        let r = RemoteTree::build(ROOT, &[doc, outside]);
        assert!(r.nodes.is_empty());
    }

    #[test]
    fn both_renamed_differently_keeps_local_name() {
        let e = vec![entry("u1", "a.txt", "r1", ROOT, Some("A"))];
        let mut e2 = e.clone();
        e2[0].local_path = p("local.txt");
        let l = local(&[("local.txt", Some("A"))]);
        let r = RemoteTree::build(ROOT, &[ritem("r1", "remote.txt", ROOT, Some("A"))]);
        let pl = plan(&e2, &l, &r);
        assert_eq!(pl.actions.len(), 1);
        assert_eq!(pl.actions[0].op, Op::MoveRemote);
        assert_eq!(pl.actions[0].conflict, Some(ConflictKind::RenameRename));
    }
}

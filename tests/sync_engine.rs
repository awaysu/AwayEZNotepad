//! Multi-device sync scenarios against the in-process fake Google Drive.
//! Each `Device` has its own notes folder and sync.db; they share one Drive.

mod support;

use away_ez_notepad::sync::database as db;
use away_ez_notepad::sync::engine::SyncError;
use away_ez_notepad::sync::google_drive::DriveError;
use std::collections::BTreeMap;
use support::fake_drive::FakeDrive;
use support::{Device, settle};

fn files(t: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    t.iter()
        .filter(|(k, _)| !k.ends_with('/'))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

#[tokio::test]
async fn initial_upload_and_download_between_devices() {
    let fake = FakeDrive::start().await;
    let mut win = Device::new(&fake, "Windows");
    let mut linux = Device::new(&fake, "Linux");
    win.write("start.txt", "todo");
    win.write("meeting.txt", "會議紀錄");
    win.write("Projects/project_a.txt", "A");
    win.write("Projects/Deep/x.txt", "X");
    win.mkdir("Empty");

    let r = win.sync().await;
    assert_eq!(r.uploaded, 4);
    linux.sync().await;
    assert_eq!(linux.tree(), win.tree());
    assert_eq!(files(&fake.tree()), files(&win.tree()));
    assert!(fake.tree().contains_key("Empty/"));
    // Notes are plain text files, not Google Docs.
    let id = fake.id_of("meeting.txt").unwrap();
    assert_eq!(fake.file(&id).unwrap().mime, "text/plain");
    // Second sync is a no-op.
    assert_eq!(win.sync().await.total(), 0);
    assert_eq!(linux.sync().await.total(), 0);
}

#[tokio::test]
async fn edits_propagate_in_both_directions() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Linux");
    let mut b = Device::new(&fake, "macOS");
    a.write("note.txt", "v1");
    settle(&mut [&mut a, &mut b]).await;
    a.write("note.txt", "v2 from linux");
    a.sync().await;
    b.sync().await;
    assert_eq!(b.read("note.txt").unwrap(), "v2 from linux");
    b.write("note.txt", "v3 from mac");
    b.sync().await;
    a.sync().await;
    assert_eq!(a.read("note.txt").unwrap(), "v3 from mac");
    assert!(a.conflicts().is_empty() && b.conflicts().is_empty());
}

#[tokio::test]
async fn app_rename_and_move_keep_drive_ids() {
    let fake = FakeDrive::start().await;
    let mut win = Device::new(&fake, "Windows");
    let mut mac = Device::new(&fake, "macOS");
    win.write("a.txt", "A");
    win.write("Folder/b.txt", "B");
    settle(&mut [&mut win, &mut mac]).await;
    let id_a = fake.id_of("a.txt").unwrap();
    let id_folder = fake.id_of("Folder").unwrap();
    let files_before = fake.file_count();

    let m = win.manager();
    let a = away_ez_notepad::notes::RelPath::parse("a.txt").unwrap();
    let renamed = m.rename(&a, "renamed.txt").unwrap();
    let folder = away_ez_notepad::notes::RelPath::parse("Folder").unwrap();
    m.move_into(&renamed, Some(&folder)).unwrap();
    m.rename(&folder, "Archive").unwrap();
    win.sync().await;
    mac.sync().await;

    assert_eq!(
        fake.id_of("Archive/renamed.txt").unwrap(),
        id_a,
        "same Drive file"
    );
    assert_eq!(fake.id_of("Archive").unwrap(), id_folder);
    assert_eq!(
        fake.file_count(),
        files_before,
        "no files created or deleted"
    );
    assert_eq!(mac.read("Archive/renamed.txt").unwrap(), "A");
    assert_eq!(mac.read("Archive/b.txt").unwrap(), "B");
    assert!(mac.read("a.txt").is_none());
    assert_eq!(mac.tree(), win.tree());
}

#[tokio::test]
async fn external_move_detected_by_content() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Linux");
    let mut b = Device::new(&fake, "Windows");
    a.write("x.txt", "unique content");
    settle(&mut [&mut a, &mut b]).await;
    let id = fake.id_of("x.txt").unwrap();
    // Moved with another program (no journal).
    std::fs::create_dir_all(a.root.join("Sub")).unwrap();
    std::fs::rename(a.root.join("x.txt"), a.root.join("Sub/y.txt")).unwrap();
    settle(&mut [&mut a, &mut b]).await;
    assert_eq!(fake.id_of("Sub/y.txt").unwrap(), id);
    assert_eq!(b.read("Sub/y.txt").unwrap(), "unique content");
    assert!(b.read("x.txt").is_none());
}

#[tokio::test]
async fn deletes_propagate_without_resurrection() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "Linux");
    let mut c = Device::new(&fake, "macOS");
    a.write("keep.txt", "k");
    a.write("gone.txt", "g");
    a.write("Dir/inner.txt", "i");
    settle(&mut [&mut a, &mut b, &mut c]).await;
    let gone_id = fake.id_of("gone.txt").unwrap();

    // c is offline for a while and still holds the old files.
    c.go_offline();
    a.remove("gone.txt");
    a.remove("Dir");
    a.sync().await;
    // Moved to Drive trash, not hard-deleted.
    assert!(fake.file(&gone_id).unwrap().trashed);
    b.sync().await;
    assert!(b.read("gone.txt").is_none());
    assert!(b.read("Dir/inner.txt").is_none());
    // Deleted locally into the recoverable app trash.
    assert!(
        walkdir::WalkDir::new(b.dir.path().join("Internal/Trash"))
            .into_iter()
            .flatten()
            .any(|e| e.file_name() == "gone.txt")
    );

    // c comes back: its stale copies must not re-create the files.
    assert!(matches!(
        c.try_sync().await,
        Err(SyncError::Drive(DriveError::Network(_)))
    ));
    c.restart(&fake);
    settle(&mut [&mut a, &mut b, &mut c]).await;
    assert!(c.read("gone.txt").is_none());
    assert!(fake.id_of("gone.txt").is_none());
    assert!(fake.id_of("Dir").is_none());
    assert_eq!(files(&c.tree()), files(&a.tree()));
}

#[tokio::test]
async fn offline_changes_survive_restart_and_upload_later() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "Linux");
    a.write("existing.txt", "old");
    a.write("bye.txt", "bye");
    settle(&mut [&mut a, &mut b]).await;

    a.go_offline();
    a.write("new offline.txt", "created offline");
    a.write("existing.txt", "edited offline");
    a.remove("bye.txt");
    a.mkdir("Offline Folder");
    let err = a.try_sync().await.unwrap_err();
    assert!(
        matches!(err, SyncError::Drive(ref e) if e.is_offline()),
        "{err}"
    );
    let pending = a.engine.pending_count().unwrap();
    assert!(pending >= 4, "pending = {pending}");

    // App restarts with network back.
    a.restart(&fake);
    a.sync().await;
    assert_eq!(a.engine.pending_count().unwrap(), 0);
    b.sync().await;
    assert_eq!(b.read("new offline.txt").unwrap(), "created offline");
    assert_eq!(b.read("existing.txt").unwrap(), "edited offline");
    assert!(b.read("bye.txt").is_none());
    assert!(b.root.join("Offline Folder").is_dir());
}

#[tokio::test]
async fn concurrent_edits_keep_both_versions() {
    let fake = FakeDrive::start().await;
    let mut win = Device::new(&fake, "Windows");
    let mut mac = Device::new(&fake, "macOS");
    win.write("meeting.txt", "base");
    settle(&mut [&mut win, &mut mac]).await;

    win.go_offline();
    mac.go_offline();
    win.write("meeting.txt", "Version A (Windows)");
    mac.write("meeting.txt", "Version B (macOS)");
    mac.restart(&fake);
    mac.sync().await; // macOS reconnects first: Drive now has B
    win.restart(&fake);
    let r = win.sync().await;
    assert_eq!(r.conflicts, 1);
    // Windows keeps its own version under the original name…
    assert_eq!(win.read("meeting.txt").unwrap(), "Version A (Windows)");
    // …and the macOS version as a conflict copy named after macOS.
    let copies = win.files_matching("meeting_conflict_macOS_");
    assert_eq!(copies.len(), 1, "{:?}", win.tree());
    assert_eq!(win.read(&copies[0]).unwrap(), "Version B (macOS)");
    assert_eq!(win.conflicts().len(), 1);

    settle(&mut [&mut win, &mut mac]).await;
    // Both versions exist everywhere; nothing was silently lost.
    for d in [&win, &mac] {
        let contents: Vec<String> = files(&d.tree()).into_values().collect();
        assert!(contents.contains(&"Version A (Windows)".to_string()));
        assert!(contents.contains(&"Version B (macOS)".to_string()));
    }
    assert_eq!(files(&win.tree()), files(&mac.tree()));
}

#[tokio::test]
async fn delete_vs_edit_is_a_conflict_and_edit_wins() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "Linux");
    a.write("x.txt", "base");
    a.write("y.txt", "base");
    settle(&mut [&mut a, &mut b]).await;

    // x: deleted on A, edited on B (B syncs first)
    // y: edited on A, deleted on B (B syncs first)
    a.remove("x.txt");
    a.write("y.txt", "A edited y");
    b.write("x.txt", "B edited x");
    b.remove("y.txt");
    b.sync().await;
    let r = a.sync().await;
    assert_eq!(r.conflicts, 2, "{r:?}");
    settle(&mut [&mut a, &mut b]).await;
    for d in [&a, &b] {
        assert_eq!(d.read("x.txt").unwrap(), "B edited x");
        assert_eq!(d.read("y.txt").unwrap(), "A edited y");
    }
}

#[tokio::test]
async fn changes_made_in_drive_web_ui_are_detected() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("web.txt", "local");
    a.write("Folder/f.txt", "f");
    a.sync().await;
    let id = fake.id_of("web.txt").unwrap();
    fake.web_edit(&id, "edited in browser");
    let folder = fake.id_of("Folder").unwrap();
    let f_id = fake.id_of("Folder/f.txt").unwrap();
    fake.web_move(&f_id, &fake.app_root().unwrap());
    let created = fake.web_create(&folder, "from-web.txt", "hello");
    let _ = created;
    a.sync().await;
    assert_eq!(a.read("web.txt").unwrap(), "edited in browser");
    assert_eq!(a.read("f.txt").unwrap(), "f");
    assert_eq!(a.read("Folder/from-web.txt").unwrap(), "hello");

    // Permanently deleted in Drive → removed locally (to the app trash).
    fake.web_delete_forever(&id);
    a.sync().await;
    assert!(a.read("web.txt").is_none());
}

#[tokio::test]
async fn transient_http_errors_are_retried() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    fake.force_statuses(&[503, 500, 429]);
    a.sync().await;
    fake.force_statuses(&[403]); // userRateLimitExceeded
    a.write("b.txt", "B");
    a.sync().await;
    assert_eq!(files(&fake.tree()).len(), 2);
}

#[tokio::test]
async fn persistent_server_errors_surface_and_recover() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    fake.force_statuses(&[503; 10]);
    let err = a.try_sync().await.unwrap_err();
    assert!(
        matches!(err, SyncError::Drive(DriveError::Server(503, _))),
        "{err}"
    );
    fake.state.lock().unwrap().requests.clear();
    // Retry later succeeds; nothing duplicated.
    let _ = a.try_sync().await;
    a.sync().await;
    assert_eq!(files(&fake.tree()).len(), 1);
}

#[tokio::test]
async fn expired_access_token_is_refreshed() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    a.sync().await;
    let before = fake.token_requests();
    fake.expire_access_tokens(); // next request gets 401
    a.write("a.txt", "A2");
    a.sync().await;
    assert!(fake.token_requests() > before);
    assert_eq!(fake.tree()["a.txt"], "A2");
}

#[tokio::test]
async fn revoked_refresh_token_requires_sign_in() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    a.sync().await;
    fake.revoke_refresh_token();
    a.write("a.txt", "A2");
    let err = a.try_sync().await.unwrap_err();
    assert!(
        matches!(err, SyncError::Drive(DriveError::AuthRequired(_))),
        "{err}"
    );
    // Local data untouched.
    assert_eq!(a.read("a.txt").unwrap(), "A2");
}

#[tokio::test]
async fn lost_create_response_does_not_duplicate() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.sync().await; // creates the root
    a.write("once.txt", "1");
    // The create is applied by Drive but the response is lost (500); the
    // client retries with the same pre-generated id and gets 409.
    fake.lose_next_responses(1);
    a.sync().await;
    let st = fake.state.lock().unwrap();
    let n = st.files.values().filter(|f| f.name == "once.txt").count();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn crash_after_create_is_recovered_without_duplicates() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    a.sync().await;
    let root = fake.app_root().unwrap();
    // Simulate: pending op written, Drive create succeeded, app crashed
    // before recording the result.
    a.write("crash.txt", "C");
    let id = "precrash001".to_string();
    {
        let conn = a.engine.db();
        db::insert_pending_op(
            conn,
            &db::PendingOp {
                op_id: "op1".into(),
                kind: "create_file".into(),
                path: "crash.txt".into(),
                remote_id: Some(id.clone()),
                uid: Some("uid-crash".into()),
                attempts: 0,
                last_error: None,
            },
        )
        .unwrap();
    }
    {
        let mut st = fake.state.lock().unwrap();
        let mut f = st.files.values().next().unwrap().clone();
        f.id = id.clone();
        f.name = "crash.txt".into();
        f.mime = "text/plain".into();
        f.parent = root.clone();
        f.content = b"C".to_vec();
        f.trashed = false;
        st.files.insert(id.clone(), f);
    }
    a.restart(&fake);
    a.sync().await;
    let st = fake.state.lock().unwrap();
    assert_eq!(
        st.files.values().filter(|f| f.name == "crash.txt").count(),
        1
    );
    drop(st);
    assert!(db::pending_ops(a.engine.db()).unwrap().is_empty());
    assert_eq!(fake.id_of("crash.txt").unwrap(), id);
}

#[tokio::test]
async fn trashed_app_folder_is_recreated_and_local_notes_kept() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    a.write("P/b.txt", "B");
    a.sync().await;
    let old_root = fake.app_root().unwrap();
    fake.web_trash(&old_root);
    a.sync().await;
    // Local notes untouched and re-uploaded into a new folder.
    assert_eq!(a.read("a.txt").unwrap(), "A");
    assert_eq!(a.read("P/b.txt").unwrap(), "B");
    let new_root = fake.app_root().unwrap();
    assert_ne!(new_root, old_root);
    assert_eq!(fake.tree()["P/b.txt"], "B");
}

#[tokio::test]
async fn moved_app_folder_keeps_working() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    a.sync().await;
    let root = fake.app_root().unwrap();
    let other = fake.web_create("root", "Some Folder", "");
    fake.state
        .lock()
        .unwrap()
        .files
        .get_mut(&other)
        .unwrap()
        .mime = support::fake_drive::FOLDER.into();
    fake.web_move(&root, &other);
    a.write("a.txt", "A2");
    a.sync().await;
    assert_eq!(
        String::from_utf8(fake.file(&fake_id(&fake, &root, "a.txt")).unwrap().content).unwrap(),
        "A2"
    );
}

fn fake_id(fake: &FakeDrive, parent: &str, name: &str) -> String {
    let st = fake.state.lock().unwrap();
    st.files
        .values()
        .find(|f| f.parent == parent && f.name == name)
        .unwrap()
        .id
        .clone()
}

#[tokio::test]
async fn second_device_finds_existing_folder_instead_of_creating_one() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "macOS");
    a.write("a.txt", "A");
    a.sync().await;
    b.sync().await;
    let st = fake.state.lock().unwrap();
    let roots = st
        .files
        .values()
        .filter(|f| f.name == "AwayEZNotepad")
        .count();
    assert_eq!(roots, 1);
}

#[tokio::test]
async fn first_sync_merges_existing_local_notes() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "Linux");
    a.write("same.txt", "identical");
    a.write("diff.txt", "from windows");
    a.sync().await;
    // b already had notes before ever signing in.
    b.write("same.txt", "identical");
    b.write("diff.txt", "from linux");
    b.write("only-b.txt", "b");
    settle(&mut [&mut a, &mut b]).await;
    assert_eq!(files(&a.tree()), files(&b.tree()));
    let all: Vec<String> = files(&a.tree()).into_values().collect();
    assert!(all.contains(&"from windows".to_string()));
    assert!(all.contains(&"from linux".to_string()));
    assert_eq!(a.read("only-b.txt").unwrap(), "b");
    assert_eq!(
        fake.state
            .lock()
            .unwrap()
            .files
            .values()
            .filter(|f| f.name == "same.txt")
            .count(),
        1
    );
}

#[tokio::test]
async fn account_switch_keeps_local_notes() {
    let fake1 = FakeDrive::start().await;
    let fake2 = FakeDrive::start().await;
    let mut a = Device::new(&fake1, "Windows");
    a.write("mine.txt", "M");
    a.sync().await;
    // Sign in with another account: mapping reset, new Drive.
    db::reset_remote_mapping(a.engine.db_mut()).unwrap();
    a.restart(&fake2);
    a.sync().await;
    assert_eq!(a.read("mine.txt").unwrap(), "M");
    assert_eq!(fake2.tree()["mine.txt"], "M");
    // The first account's data is untouched.
    assert_eq!(fake1.tree()["mine.txt"], "M");
}

#[tokio::test]
async fn names_differing_only_by_case_converge() {
    let fake = FakeDrive::start().await;
    let mut linux = Device::new(&fake, "Linux");
    linux.sync().await;
    let root = fake.app_root().unwrap();
    fake.web_create(&root, "Note.txt", "upper");
    fake.web_create(&root, "note.txt", "lower");
    let mut win = Device::new(&fake, "Windows");
    settle(&mut [&mut win, &mut linux]).await;
    // Both contents survive on every device with case-insensitively distinct names.
    for d in [&win, &linux] {
        let t = files(&d.tree());
        assert_eq!(t.len(), 2, "{t:?}");
        let mut v: Vec<_> = t.values().cloned().collect();
        v.sort();
        assert_eq!(v, vec!["lower", "upper"]);
        let keys: std::collections::HashSet<String> = t.keys().map(|k| k.to_lowercase()).collect();
        assert_eq!(keys.len(), 2);
    }
    assert_eq!(files(&win.tree()), files(&linux.tree()));
}

#[tokio::test]
async fn invalid_remote_names_are_made_portable() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.sync().await;
    let root = fake.app_root().unwrap();
    fake.web_create(&root, "a:b?.txt", "x");
    let mut b = Device::new(&fake, "macOS");
    settle(&mut [&mut a, &mut b]).await;
    assert_eq!(a.read("a_b_.txt").unwrap(), "x");
    assert!(fake.tree().contains_key("a_b_.txt"), "renamed in Drive too");
    assert_eq!(b.read("a_b_.txt").unwrap(), "x");
}

#[tokio::test]
async fn many_files_with_pagination() {
    let fake = FakeDrive::start().await;
    fake.set_page_sizes(7, 9);
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "Linux");
    for f in 0..12 {
        for n in 0..10 {
            a.write(&format!("Folder {f}/Sub/note {n}.txt"), &format!("{f}-{n}"));
        }
    }
    a.sync().await;
    b.sync().await;
    assert_eq!(files(&b.tree()).len(), 120);
    assert_eq!(b.tree(), a.tree());
    // Incremental changes across pages.
    for n in 0..20 {
        a.write(
            &format!("Folder 3/Sub/note {}.txt", n % 10),
            &format!("edit {n}"),
        );
        a.write(&format!("new {n}.txt"), "n");
    }
    a.sync().await;
    b.sync().await;
    assert_eq!(b.tree(), a.tree());
}

#[tokio::test]
async fn expired_change_token_falls_back_to_full_listing() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "Linux");
    a.write("a.txt", "A");
    settle(&mut [&mut a, &mut b]).await;
    a.write("a.txt", "A2");
    a.sync().await;
    fake.invalidate_page_tokens();
    b.sync().await;
    assert_eq!(b.read("a.txt").unwrap(), "A2");
}

#[tokio::test]
async fn mass_deletion_requires_confirmation() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    for n in 0..20 {
        a.write(&format!("n{n}.txt"), "x");
    }
    a.sync().await;
    for n in 0..20 {
        a.remove(&format!("n{n}.txt"));
    }
    let err = a.try_sync().await.unwrap_err();
    assert!(
        matches!(
            err,
            SyncError::MassDeletion {
                count: 20,
                total: 20
            }
        ),
        "{err}"
    );
    assert_eq!(files(&fake.tree()).len(), 20, "nothing deleted yet");
    a.engine.sync(true).await.unwrap();
    assert!(files(&fake.tree()).is_empty());
}

#[tokio::test]
async fn missing_notes_folder_never_deletes_remote() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("a.txt", "A");
    a.sync().await;
    std::fs::remove_dir_all(&a.root).unwrap(); // e.g. unplugged drive
    assert!(matches!(a.try_sync().await, Err(SyncError::Local(_))));
    assert_eq!(fake.tree()["a.txt"], "A");
}

#[tokio::test]
async fn edit_during_sync_is_not_overwritten() {
    // Remote has a newer version, local file is edited between planning and
    // download: the engine must detect it and turn it into a conflict.
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("x.txt", "base");
    a.sync().await;
    let id = fake.id_of("x.txt").unwrap();
    fake.web_edit(&id, "remote edit");
    // Local edit lands too (as if typed while sync started).
    a.write("x.txt", "local edit");
    a.sync().await;
    assert_eq!(a.read("x.txt").unwrap(), "local edit");
    let copies = a.files_matching("_conflict_");
    assert_eq!(copies.len(), 1);
    assert_eq!(a.read(&copies[0]).unwrap(), "remote edit");
}

#[tokio::test]
async fn bom_and_unicode_content_round_trip_byte_exact() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    let mut b = Device::new(&fake, "Linux");
    let bytes = "\u{feff}中文 ✓ emoji 😀\r\nline2".as_bytes().to_vec();
    std::fs::write(a.root.join("bom.txt"), &bytes).unwrap();
    settle(&mut [&mut a, &mut b]).await;
    assert_eq!(std::fs::read(b.root.join("bom.txt")).unwrap(), bytes);
}

#[tokio::test]
async fn sync_messages_follow_ui_language() {
    use away_ez_notepad::config::Language;
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.engine.cfg.lang = Language::Zh;
    a.write("m.txt", "base");
    a.sync().await;
    let id = fake.id_of("m.txt").unwrap();
    fake.web_edit(&id, "remote");
    a.write("m.txt", "local");
    a.sync().await;
    let c = a.conflicts();
    assert!(
        c[0].detail.as_deref().unwrap().contains("兩個版本都已保留"),
        "{c:?}"
    );
    let log = db::recent_log(a.engine.db(), 10).unwrap();
    assert!(
        log.iter().any(|(_, _, m)| m.starts_with("同步完成：")),
        "{log:?}"
    );
    assert!(
        log.iter().any(|(_, _, m)| m.contains("發生衝突")),
        "{log:?}"
    );
}

#[tokio::test]
async fn new_computer_without_notes_never_empties_the_first_one() {
    let fake = FakeDrive::start().await;
    // Computer A: many notes and a real Todo.
    let mut a = Device::new(&fake, "Windows");
    a.write("start.txt", "A 的代辦事項");
    for n in 0..30 {
        a.write(
            &format!("Folder {}/note {n}.txt", n % 3),
            &format!("content {n}"),
        );
    }
    a.sync().await;
    // Computer B: brand-new install, only the placeholder Todo.
    let mut b = Device::new(&fake, "Linux");
    b.write("start.txt", "Welcome!");
    settle(&mut [&mut a, &mut b]).await;
    // A keeps everything, B received everything, no conflict copies.
    assert_eq!(files(&a.tree()).len(), 31);
    assert_eq!(a.read("start.txt").unwrap(), "A 的代辦事項");
    assert_eq!(b.read("start.txt").unwrap(), "A 的代辦事項");
    assert_eq!(files(&b.tree()), files(&a.tree()));
    assert!(a.files_matching("_conflict_").is_empty());
    assert!(a.conflicts().is_empty() && b.conflicts().is_empty());
}

#[tokio::test]
async fn edited_todo_on_new_computer_is_kept_as_conflict() {
    let fake = FakeDrive::start().await;
    let mut a = Device::new(&fake, "Windows");
    a.write("start.txt", "A todo");
    a.sync().await;
    let mut b = Device::new(&fake, "Linux");
    b.write("start.txt", "B wrote something before signing in");
    settle(&mut [&mut a, &mut b]).await;
    let all: Vec<String> = files(&a.tree()).into_values().collect();
    assert!(all.contains(&"A todo".to_string()));
    assert!(all.contains(&"B wrote something before signing in".to_string()));
}

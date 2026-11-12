//! UI strings in Traditional Chinese and English. Field access keeps every
//! string checked at compile time.

use crate::config::Language;

macro_rules! strings {
    ($($key:ident : $zh:expr , $en:expr ;)*) => {
        #[allow(non_snake_case)]
        pub struct Strings { $(pub $key: &'static str,)* }
        pub static ZH: Strings = Strings { $($key: $zh,)* };
        pub static EN: Strings = Strings { $($key: $en,)* };
    };
}

strings! {
    // toolbar (same wording as the C# version where it existed)
    explorer: "檔案總管", "Explorer";
    explorer_tip: "在系統檔案總管開啟筆記資料夾", "Open the notes folder in the file manager";
    refresh: "重新整理", "Refresh";
    new_note: "新建", "New";
    new_folder: "新資料夾", "New Folder";
    edit: "編輯", "Edit";
    save: "存檔", "Save";
    cancel: "取消", "Cancel";
    reload_utf8: "UTF8 重新載入", "Reload UTF-8";
    zoom_in: "放大", "Zoom In";
    zoom_out: "縮小", "Zoom Out";
    wrap: "換行", "Wrap";
    backup: "備份", "Backup";
    backup_now: "立即備份", "Back up now";
    restore: "從備份還原…", "Restore from backup…";
    restore_short: "還原/匯入", "Restore";
    hide_search: "隱藏搜尋面板", "Hide search panel";
    show_search: "顯示搜尋面板", "Show search panel";
    open_backups: "開啟備份資料夾", "Open backups folder";
    import_legacy: "匯入舊版資料…", "Import old awEZNotepad…";
    language_toggle: "中/En", "En/中";
    theme: "主題", "Theme";
    settings: "設定", "Settings";
    about: "關於", "About";
    todo: "代辦事項", "Todo List";
    line_dash_tip: "插入 ----", "Insert ----";
    line_eq_tip: "插入 ====", "Insert ====";
    conflicts: "衝突", "Conflicts";

    // tree
    notes: "筆記", "Notes";
    open: "開啟", "Open";
    rename: "更名", "Rename";
    move_to: "搬移至…", "Move To…";
    delete: "刪除", "Delete";
    show_in_folder: "在檔案總管中顯示", "Show in file manager";
    new_note_here: "在此新增筆記", "New note here";
    new_folder_here: "在此新增資料夾", "New folder here";
    empty_folder: "（空）", "(empty)";

    // dialogs
    ok: "確定", "OK";
    close: "關閉", "Close";
    name: "名稱：", "Name:";
    file_name: "檔名：", "Name:";
    new_name: "新名稱：", "New name:";
    target_folder: "目標資料夾：", "Target folder:";
    root_folder: "（根目錄）", "(Root)";
    move_btn: "搬移", "Move";
    confirm_delete: "確認刪除", "Confirm Delete";
    delete_file_q: "確定要刪除此檔案？", "Are you sure you want to delete this file?";
    delete_folder_q: "確定要刪除此資料夾及其所有內容？", "Delete this folder and everything in it?";
    delete_to_trash_note: "項目會移到資源回收筒，可以復原。", "The item goes to the recycle bin and can be restored.";
    type_name_to_confirm: "請輸入名稱以確認：", "Type the name to confirm:";
    deleted: "刪除完成", "Deleted.";
    moved: "已搬移", "Moved.";
    renamed: "已更名", "Renamed.";
    saved: "已存檔", "Saved.";
    created: "已建立", "Created.";
    unsaved_title: "尚未儲存", "Unsaved changes";
    unsaved_body: "目前的筆記有尚未儲存的修改。", "The current note has unsaved changes.";
    save_changes: "儲存", "Save";
    discard_changes: "不儲存", "Don't save";
    error: "錯誤", "Error";
    not_utf8_warning: "此檔案不是有效的 UTF-8，編輯並存檔會將無法辨識的字元替換掉。仍要編輯嗎？", "This file is not valid UTF-8. Saving will replace unreadable bytes. Edit anyway?";
    edit_anyway: "仍要編輯", "Edit anyway";
    external_changed: "此檔案已被其他程式或同步更新。", "This file was changed outside the editor (another program or sync).";
    external_changed_dirty: "此檔案已在外部變更，而你有尚未儲存的修改。", "This file changed on disk while you have unsaved edits.";
    reload: "重新載入", "Reload";
    keep_mine: "保留我的修改", "Keep my edits";
    save_as_copy: "另存成副本", "Save as copy";
    file_deleted_outside: "此檔案已被刪除或搬移。", "This file was deleted or moved.";
    disk_conflict_q: "磁碟上的檔案在你編輯期間被修改了。要怎麼處理？", "The file on disk changed while you were editing. What should happen?";
    overwrite: "覆蓋", "Overwrite";
    large_file_warning: "大型檔案：編輯可能較慢。", "Large file: editing may be slow.";

    // editor/status
    read_only: "唯讀", "Read-only";
    editing: "編輯中", "Editing";
    no_file: "從左側選擇筆記，或按「新建」。", "Select a note on the left or click New.";
    line: "行", "Ln";
    col: "欄", "Col";
    chars: "字元", "chars";
    ready: "就緒", "Ready";

    // search
    search_keyword: "搜尋關鍵字：", "Keyword:";
    ignore_case: "不分大小寫", "Ignore Case";
    search_file: "搜尋目前檔案", "Search File";
    search_all: "搜尋全部檔案", "Search Folder";
    searching: "搜尋中…", "Searching…";
    search_done: "搜尋完成，找到 {n} 筆結果", "Search completed. Found {n} results.";
    search_cancelled: "搜尋已取消（{n} 筆）", "Search cancelled ({n} results).";
    search_truncated: "結果過多，只顯示前 {n} 筆", "Too many results; showing the first {n}.";
    stop: "停止", "Stop";
    history: "歷史", "History";
    clear_history: "清除歷史", "Clear history";
    no_results: "沒有結果", "No results";

    // backup / restore / import
    backup_done: "備份完成：", "Backup created: ";
    backup_failed: "備份失敗：", "Backup failed: ";
    restore_title: "從備份還原", "Restore from backup";
    restore_new: "新增檔案", "New files";
    restore_overwrite: "會被覆蓋的檔案", "Files that would be overwritten";
    restore_identical: "內容相同（略過）", "Identical (skipped)";
    restore_rejected: "不安全而略過的項目", "Unsafe entries skipped";
    restore_overwrite_opt: "覆蓋現有的檔案（否則只還原不存在的檔案）", "Overwrite existing files (otherwise only missing files are restored)";
    restore_safety: "還原前會自動建立目前筆記的備份。", "A backup of your current notes is created automatically before restoring.";
    restore_go: "還原", "Restore";
    restore_done: "還原完成：寫入 {w} 個檔案，略過 {s} 個。", "Restore finished: {w} files written, {s} skipped.";
    import_title: "匯入舊版 awEZNotepad", "Import old awEZNotepad";
    import_pick: "請選擇舊版 awEZNotepad 的資料夾（含 Notepad 資料夾與 start.txt）", "Choose the old awEZNotepad folder (with the Notepad folder and start.txt)";
    import_new: "將匯入", "Will import";
    import_identical: "已存在且相同（略過）", "Already present (skipped)";
    import_renamed: "名稱重複，將以新名稱匯入", "Name exists, imported under a new name";
    import_settings_opt: "同時匯入字體大小、語言與搜尋歷史", "Also import font size, language and search history";
    import_sync_opt: "匯入後立即上傳到 Google Drive", "Upload to Google Drive right after import";
    import_source_safe: "原始資料只會被讀取，不會被修改或刪除。", "The old files are only read; nothing is modified or deleted.";
    import_go: "匯入", "Import";
    import_done: "匯入完成：{c} 個新檔案，{r} 個改名，{i} 個略過。", "Import finished: {c} new, {r} renamed, {i} skipped.";

    // sync
    sync: "同步", "Sync";
    st_local_only: "僅本機", "Local Only";
    st_signing_in: "登入中…", "Signing in…";
    st_connected: "已連線 Google Drive", "Google Drive Connected";
    st_syncing: "同步中…", "Syncing…";
    st_synced: "已同步", "Synced";
    st_offline: "離線", "Offline";
    st_paused: "同步已暫停", "Sync Paused";
    st_conflict: "有衝突", "Conflict";
    st_auth_required: "需要重新登入", "Authentication Required";
    st_error: "同步錯誤", "Sync Error";
    st_needs_confirm: "等待確認", "Needs Confirmation";
    account: "Google 帳號", "Google account";
    last_sync: "上次成功同步", "Last successful sync";
    pending_files: "待同步項目", "Pending changes";
    conflict_files: "衝突", "Conflicts";
    recent_error: "最近錯誤", "Recent error";
    sync_now: "立即同步", "Sync Now";
    pause: "暫停", "Pause";
    resume: "繼續", "Resume";
    sign_in: "使用 Google 登入", "Sign in with Google";
    sign_out: "登出", "Sign Out";
    switch_account: "切換帳號", "Switch account";
    cancel_sign_in: "取消登入", "Cancel sign-in";
    sign_in_browser: "已在瀏覽器開啟 Google 登入頁面，完成後會自動回到這裡。", "A Google sign-in page was opened in your browser; this window updates when you finish.";
    sign_out_title: "登出 Google", "Sign out of Google";
    sign_out_body: "登出後本機筆記會保留，只是不再同步。", "Your local notes stay on this computer; they just stop syncing.";
    revoke_access: "同時撤銷 AwayEZNotepad 對 Google Drive 的授權", "Also revoke AwayEZNotepad's access to Google Drive";
    never: "從未", "Never";
    sync_log: "同步紀錄", "Sync log";
    not_configured: "尚未設定 Google OAuth Client ID，請參考 docs/GOOGLE_DRIVE_SETUP.md。", "Google OAuth Client ID is not configured; see docs/GOOGLE_DRIVE_SETUP.md.";
    mass_delete_title: "大量刪除確認", "Confirm large deletion";
    mass_delete_body: "此次同步將刪除 {n} 個筆記（共 {t} 個）。這可能是誤刪或資料夾被移動。被刪除的檔案會進入垃圾桶。要繼續嗎？", "This sync would delete {n} of {t} notes. This may be an accident or a moved folder. Deleted files go to the trash. Continue?";
    allow_delete: "允許刪除並同步", "Allow and sync";
    keep_paused: "先不要", "Not now";
    privacy_note: "筆記儲存在這台電腦，以及你授權的 Google Drive「AwayEZNotepad」資料夾。AwayEZNotepad 沒有任何伺服器，也不會分享你的筆記。", "Notes are stored on this computer and in the \"AwayEZNotepad\" folder of the Google Drive you authorize. AwayEZNotepad has no servers and never shares your notes.";

    // conflicts
    conflict_center: "衝突處理", "Resolve conflicts";
    no_conflicts: "沒有衝突。", "No conflicts.";
    this_device: "這台電腦", "This device";
    other_version: "另一個版本", "Other version";
    use_mine: "保留本機版本", "Keep local";
    use_other: "保留雲端/另一版本", "Keep cloud / other";
    keep_both: "兩者都保留", "Keep both";
    manual_merge: "手動合併", "Merge manually";
    save_merge: "儲存合併結果", "Save merged result";
    conflict_copy: "衝突副本", "Conflict copy";
    original_missing: "原始筆記已不存在", "Original note no longer exists";
    dismiss: "知道了", "Dismiss";
    notices: "同步通知", "Sync notices";

    // settings
    general: "一般", "General";
    editor: "編輯器", "Editor";
    cloud_sync: "雲端同步", "Cloud Sync";
    provider: "服務：", "Provider:";
    status: "狀態：", "Status:";
    local_notes_folder: "本機筆記資料夾：", "Local Notes Folder:";
    choose_folder: "選擇資料夾", "Choose Folder";
    default_location: "使用預設位置", "Use default";
    auto_sync: "自動同步", "Auto Sync";
    enable: "啟用", "Enable";
    sync_interval: "同步間隔：", "Sync Interval:";
    minutes: "分鐘", "minutes";
    conflict_policy: "衝突處理：", "Conflict Policy:";
    keep_both_copies: "保留兩份", "Keep Both Copies";
    device_name: "裝置名稱（衝突檔名使用）：", "Device name (used in conflict file names):";
    language: "語言：", "Language:";
    theme_system: "跟隨系統", "System";
    theme_light: "淺色", "Light";
    theme_dark: "深色", "Dark";
    font_size: "編輯區字體大小：", "Editor font size:";
    tree_font_size: "左側檔案列表字體大小：", "Note list font size:";
    line_numbers: "顯示行號", "Show line numbers";
    startup: "啟動時開啟：", "On startup open:";
    startup_todo: "代辦事項", "Todo";
    startup_last: "上次開啟的筆記", "Last note";
    delete_protection: "刪除保護：", "Delete protection:";
    dp_confirm: "確認對話框", "Confirmation dialog";
    dp_type: "輸入名稱確認", "Type the name";
    dp_none: "不確認（仍進資源回收筒）", "No confirmation (still to recycle bin)";
    use_os_trash: "刪除時移到系統資源回收筒", "Move deleted items to the system recycle bin";
    oauth_client: "OAuth Client ID（進階）：", "OAuth Client ID (advanced):";
    oauth_secret: "OAuth Client Secret（桌面版非機密，可留空）：", "OAuth client secret (not confidential for desktop apps, optional):";
    notes_dir_changed: "已變更筆記資料夾。同步會重新比對本機與雲端，不會刪除任何檔案。", "Notes folder changed. Sync will re-compare local and cloud files; nothing is deleted.";
    open_trash: "開啟同步垃圾桶", "Open sync trash folder";
    data_location: "資料位置：", "Data location:";
    apply: "套用", "Apply";
    nav_look: "外觀", "Appearance";
    nav_files: "檔案", "Files";
    grp_language: "語言", "Language";
    grp_appearance: "主題與配色", "Theme and colours";
    grp_display: "顯示", "Display";
    grp_startup: "啟動", "Startup";
    grp_notes_dir: "Notepad 目錄（筆記存放位置）", "Notepad folder (where notes are stored)";
    grp_delete: "刪除", "Delete";
    grp_data: "資料位置", "Data location";
    grp_account: "Google 帳號", "Google account";
    grp_sync_options: "同步選項", "Sync options";
    grp_oauth: "OAuth 用戶端", "OAuth client";
    grp_other: "其他", "Other";
    reset_defaults: "回到預設", "Reset to defaults";
    browse: "瀏覽…", "Browse…";
    open_folder: "開啟資料夾", "Open folder";
    default_is: "預設位置：", "Default: ";
    notes_dir_hint: "按「確定」後改用新的目錄。原目錄裡的筆記不會被搬移或刪除；若要沿用，請先把檔案複製過去（或用「還原」）。已登入同步時，雲端的筆記會下載到新目錄。", "Takes effect after OK. Notes in the old folder are not moved or deleted; copy them over (or use Restore) to keep using them. When signed in, notes from the cloud are downloaded into the new folder.";
    notes_dir_invalid: "無法使用這個 Notepad 目錄：", "Cannot use this Notepad folder:";
    sync_disabled_hint: "未登入時，AwayEZNotepad 是完整的本機筆記軟體。", "Without signing in, AwayEZNotepad works fully as a local notepad.";
    keyring_missing: "找不到系統憑證儲存區，登入狀態不會被保存。", "No system credential store found; sign-in will not be remembered.";

    // about
    check_update: "檢查更新", "Check for updates";
    checking_update: "正在檢查…", "Checking…";
    up_to_date: "已是最新版本", "You have the latest version";
    new_version: "有新版本：", "New version available: ";
    go_download: "前往下載頁", "Open download page";
    update_failed: "無法檢查更新：", "Could not check for updates: ";
    check_update_tip: "連到 awaysu.cc 查詢最新版本（只送出程式名稱、平台與目前版本）", "Asks awaysu.cc for the latest version (sends only the app name, platform and current version)";
    about_text: "AwayEZNotepad — 簡單、快速、本機優先的筆記軟體，支援 Google Drive 同步。", "AwayEZNotepad — a simple, fast, local-first notepad with Google Drive sync.";
    internal_data: "內部資料（同步資料庫、垃圾桶）", "Internal data (sync db, trash)";
    font_in_use: "中文字型：", "CJK font: ";
    advanced: "進階", "Advanced";
    scope_note: "Google Drive 權限：只存取本程式建立的檔案（drive.file）", "Google Drive access: only files this app creates (drive.file)";
    oauth_help: "教學：如何取得？", "Guide: how do I get these?";
    oauth_help_title: "如何取得 OAuth Client ID 與 Secret", "Getting an OAuth Client ID and Secret";
    oauth_help_body: "1. 開啟 https://console.cloud.google.com/ 並用 Google 帳號登入。\n\n2. 上方專案選單 → 新增專案（New Project），名稱例如 AwayEZNotepad → 建立。\n\n3. 左側選單「API 和服務」→「程式庫」（Library），搜尋「Google Drive API」→ 啟用（Enable）。\n\n4. 「API 和服務」→「OAuth 同意畫面」（或 Google Auth Platform）：\n   • 應用程式名稱填 AwayEZNotepad，並填入支援與聯絡 email。\n   • 目標對象（Audience）選「外部」（External）。\n   • 資料存取（Data Access）→ 新增範圍：https://www.googleapis.com/auth/drive.file\n   • 測試使用者（Test users）：加入要同步的 Google 帳號。\n\n5. 「API 和服務」→「憑證」（Credentials）→ 建立憑證 → OAuth 用戶端 ID\n   （或 Google Auth Platform →「用戶端」→ 建立用戶端）：\n   • 應用程式類型選「電腦版應用程式」（Desktop app），名稱自訂 → 建立。\n\n6. 建立完成後會顯示「用戶端 ID」（xxxx.apps.googleusercontent.com）與「用戶端密碼」（GOCSPX-…）。\n   分別複製貼到這裡的 Client ID 與 Client Secret 欄位 → 確定。\n\n7. 回到主畫面，按右上角同步狀態 →「使用 Google 登入」。\n\n提醒：\n• 用戶端類型不要選「網頁應用程式」，否則登入會出現 redirect_uri_mismatch。\n• 應用程式在「測試」狀態時，登入約 7 天會失效需重新登入；發布為「正式版」即可避免。\n• 多台電腦同步時，要用同一組 Client ID 與同一個 Google 帳號。", "1. Open https://console.cloud.google.com/ and sign in with your Google account.\n\n2. Project menu at the top → New Project, name it e.g. AwayEZNotepad → Create.\n\n3. APIs & Services → Library, search for \"Google Drive API\" → Enable.\n\n4. APIs & Services → OAuth consent screen (or Google Auth Platform):\n   • App name AwayEZNotepad, plus the support and contact email.\n   • Audience: External.\n   • Data Access → Add scope: https://www.googleapis.com/auth/drive.file\n   • Test users: add the Google accounts that will sync.\n\n5. APIs & Services → Credentials → Create credentials → OAuth client ID\n   (or Google Auth Platform → Clients → Create client):\n   • Application type: Desktop app, any name → Create.\n\n6. The result shows the Client ID (xxxx.apps.googleusercontent.com) and Client secret (GOCSPX-…).\n   Paste them into the Client ID and Client Secret fields here → OK.\n\n7. In the main window, click the sync status at the top right → Sign in with Google.\n\nNotes:\n• Do not create a \"Web application\" client, or sign-in fails with redirect_uri_mismatch.\n• While the app is in Testing, sign-in expires after about 7 days; publish it to Production to avoid that.\n• To sync between computers, use the same Client ID and the same Google account.";
    open_console: "開啟 Google Cloud Console", "Open Google Cloud Console";
    color_scheme: "配色：", "Colour scheme:";
    scheme_blue: "淡藍色", "Light blue";
    scheme_red: "淡紅色", "Light red";
    scheme_gray: "淡灰色", "Light grey";
    cut: "剪下", "Cut";
    copy: "複製", "Copy";
    copy_tip: "複製選取的文字 (Ctrl+C)", "Copy selected text (Ctrl+C)";
    copied: "已複製", "Copied";
    paste: "貼上", "Paste";
    select_all: "全選", "Select All";
    already_running: "AwayEZNotepad 已經在執行中。", "AwayEZNotepad is already running.";
}

pub fn strings(lang: Language) -> &'static Strings {
    match lang {
        Language::Zh => &ZH,
        Language::En => &EN,
    }
}

/// Replace `{key}` placeholders.
pub fn fmt(template: &str, args: &[(&str, String)]) -> String {
    let mut s = template.to_string();
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

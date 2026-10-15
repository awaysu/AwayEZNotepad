//! User-facing sync messages (sync log, status panel, conflict notes) in
//! Traditional Chinese or English, following the UI language.

use super::engine::{SyncError, SyncReport};
use super::google_drive::DriveError;
use super::google_drive::auth::SignInError;
use super::planner::Op;
use crate::config::Language;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Msg {
    pub lang: Language,
}

impl Msg {
    pub fn new(lang: Language) -> Self {
        Msg { lang }
    }

    fn zh(&self) -> bool {
        self.lang == Language::Zh
    }

    fn pick(&self, zh: String, en: String) -> String {
        if self.zh() { zh } else { en }
    }

    pub fn op_name(&self, op: Op) -> &'static str {
        let (zh, en) = match op {
            Op::Link => ("連結", "link"),
            Op::Rebase => ("更新同步基準", "rebase"),
            Op::Forget => ("移除同步記錄", "forget"),
            Op::CreateLocalFolder => ("建立本機資料夾", "create local folder"),
            Op::CreateRemoteFolder => ("建立雲端資料夾", "create Drive folder"),
            Op::MoveLocal => ("移動本機檔案", "move local item"),
            Op::MoveRemote => ("移動雲端檔案", "move Drive item"),
            Op::Download => ("下載", "download"),
            Op::Upload => ("上傳", "upload"),
            Op::PullContent => ("下載更新", "download update"),
            Op::PushContent => ("上傳更新", "upload update"),
            Op::ConflictCopy => ("建立衝突副本", "save conflict copy"),
            Op::TrashRemote => ("刪除雲端檔案", "delete in Drive"),
            Op::DeleteLocal => ("刪除本機檔案", "delete local item"),
        };
        if self.zh() { zh } else { en }
    }

    pub fn notes_missing(&self, path: &str) -> String {
        self.pick(
            format!("找不到筆記資料夾 {path}，為保護資料已暫停同步"),
            format!("notes folder {path} is missing; sync paused to protect your data"),
        )
    }

    pub fn action_failed(&self, op: Op, path: &str, err: &str) -> String {
        self.pick(
            format!("{}「{path}」失敗：{err}", self.op_name(op)),
            format!("{} {path} failed: {err}", self.op_name(op)),
        )
    }

    pub fn summary(&self, r: &SyncReport) -> String {
        self.pick(
            format!(
                "同步完成：上傳 {}、下載 {}、移動 {}、本機刪除 {}、雲端刪除 {}、衝突 {}",
                r.uploaded, r.downloaded, r.moved, r.deleted_local, r.deleted_remote, r.conflicts
            ),
            format!(
                "sync: {} up, {} down, {} moved, {} deleted locally, {} deleted in Drive, {} conflicts",
                r.uploaded, r.downloaded, r.moved, r.deleted_local, r.deleted_remote, r.conflicts
            ),
        )
    }

    pub fn multiple_roots(&self, n: usize, id: &str) -> String {
        self.pick(
            format!("Google Drive 中有 {n} 個 AwayEZNotepad 資料夾，使用最早建立的那個（{id}）"),
            format!("{n} AwayEZNotepad folders found in Drive; using the oldest ({id})"),
        )
    }

    pub fn creating_root(&self) -> String {
        self.pick(
            "在 Google Drive 建立 AwayEZNotepad 資料夾".into(),
            "creating AwayEZNotepad folder in Google Drive".into(),
        )
    }

    pub fn root_lost(&self) -> String {
        self.pick(
            "Google Drive 中的 AwayEZNotepad 資料夾已被刪除或移到垃圾桶；本機筆記保留，將重新上傳".into(),
            "the AwayEZNotepad folder in Google Drive was deleted or trashed; local notes are kept and will be uploaded again".into(),
        )
    }

    pub fn root_failed(&self) -> String {
        self.pick(
            "無法建立或找到 Google Drive 資料夾".into(),
            "could not establish the Drive folder".into(),
        )
    }

    pub fn token_expired(&self) -> String {
        self.pick(
            "變更追蹤憑證已過期，重新完整比對雲端檔案".into(),
            "change token expired; doing a full listing".into(),
        )
    }

    pub fn recovered_upload(&self, path: &str) -> String {
        self.pick(
            format!("已恢復上次中斷的上傳：{path}"),
            format!("recovered interrupted upload of {path}"),
        )
    }

    pub fn detail_deleted_here_edited_there(&self) -> String {
        self.pick(
            "這台電腦刪除了此筆記，但另一台電腦修改過它；已還原修改後的版本".into(),
            "deleted on this device but edited on another; the edited version was restored".into(),
        )
    }

    pub fn detail_edited_here_deleted_there(&self) -> String {
        self.pick(
            "這台電腦修改了此筆記，但另一台電腦刪除了它；已重新上傳你的版本".into(),
            "edited on this device but deleted on another; your version was uploaded again".into(),
        )
    }

    pub fn detail_renamed_both(&self, other_name: &str) -> String {
        self.pick(
            format!("另一台電腦把它改名為「{other_name}」；已保留這台電腦的名稱"),
            format!("renamed differently on another device (to \"{other_name}\"); kept this device's name"),
        )
    }

    pub fn detail_edited_both(&self) -> String {
        self.pick(
            "這台電腦與另一台電腦都修改了此筆記；兩個版本都已保留".into(),
            "changed on this device and on another device; both versions kept".into(),
        )
    }

    pub fn conflict_log(&self, path: &str, detail: &str) -> String {
        self.pick(
            format!("「{path}」發生衝突：{detail}"),
            format!("conflict on {path}: {detail}"),
        )
    }

    pub fn conflict_copy_log(&self, path: &str, copy: &str) -> String {
        self.pick(
            format!("「{path}」發生衝突：另一個版本已存成「{copy}」"),
            format!("conflict on {path}: the other version was saved as {copy}"),
        )
    }

    pub fn checksum_mismatch(&self, path: &str) -> String {
        self.pick(
            format!("上傳「{path}」後檢查碼不一致，下次同步會再確認"),
            format!("checksum mismatch after uploading {path}"),
        )
    }

    pub fn account_changed(&self, prev: &str, new: &str) -> String {
        self.pick(
            format!("Google 帳號已由 {prev} 切換為 {new}；本機筆記保留並與新帳號合併"),
            format!("account changed from {prev} to {new}; local notes are kept and merged"),
        )
    }

    pub fn signed_out(&self) -> String {
        self.pick(
            "已登出 Google；本機筆記已保留".into(),
            "signed out; local notes were kept".into(),
        )
    }

    pub fn items_failed(&self, n: usize) -> String {
        self.pick(
            format!("有 {n} 個項目無法同步，詳見同步紀錄"),
            format!("{n} item(s) could not be synced; see the log"),
        )
    }

    pub fn no_keyring(&self, err: &str) -> String {
        self.pick(
            format!("找不到系統憑證儲存區（{err}）；重新啟動程式後需要再次登入"),
            format!("No secure credential store available ({err}); you will need to sign in again after restarting."),
        )
    }

    pub fn db_error(&self, err: &str) -> String {
        self.pick(
            format!("同步資料庫錯誤：{err}"),
            format!("sync database error: {err}"),
        )
    }

    pub fn drive_error(&self, e: &DriveError) -> String {
        if !self.zh() {
            return e.to_string();
        }
        match e {
            DriveError::Network(d) => {
                format!("無法連線到 Google Drive（目前離線），恢復網路後會自動同步。（{d}）")
            }
            DriveError::AuthRequired(_) => "Google 授權已過期或被撤銷，請重新登入。".into(),
            DriveError::RateLimited(_) => "Google Drive 請求過於頻繁，稍後會自動重試。".into(),
            DriveError::Server(code, _) => {
                format!("Google Drive 伺服器暫時無法使用（{code}），稍後會自動重試。")
            }
            DriveError::NotFound => "Google Drive 找不到該檔案。".into(),
            DriveError::AlreadyExists => "Google Drive 中已有相同的檔案。".into(),
            DriveError::Forbidden(m) => format!("Google Drive 拒絕存取：{m}"),
            DriveError::InvalidPageToken => "變更追蹤憑證已過期。".into(),
            DriveError::Api(code, m) => format!("Google Drive API 錯誤（{code}）：{m}"),
            DriveError::Other(m) => format!("Google Drive 錯誤：{m}"),
        }
    }

    pub fn sync_error(&self, e: &SyncError) -> String {
        match e {
            SyncError::Drive(d) => self.drive_error(d),
            SyncError::MassDeletion { count, total } => self.pick(
                format!("此次同步將刪除 {count} 個筆記（共 {total} 個），等待你確認"),
                format!("{count} of {total} notes would be deleted; waiting for confirmation"),
            ),
            SyncError::Local(m) => self.pick(format!("本機錯誤：{m}"), m.clone()),
        }
    }

    pub fn sign_in_error(&self, e: &SignInError) -> String {
        if !self.zh() {
            return e.to_string();
        }
        match e {
            SignInError::NotConfigured => {
                "尚未設定 Google OAuth Client ID，請參考 docs/GOOGLE_DRIVE_SETUP.md。".into()
            }
            SignInError::Cancelled => "已取消登入。".into(),
            SignInError::TimedOut => "登入逾時，請再試一次。".into(),
            SignInError::Denied(d) => format!("Google 拒絕了登入要求：{d}"),
            SignInError::StateMismatch => "登入驗證碼不符（可能遭到攔截），已中止登入。".into(),
            SignInError::ScopeNotGranted => {
                "未授與 Google Drive 權限，請重新登入並允許存取 AwayEZNotepad 建立的檔案。".into()
            }
            SignInError::NoRefreshToken => "Google 沒有回傳長期授權，請再登入一次。".into(),
            SignInError::Io(d) => format!("登入時發生錯誤：{d}"),
            SignInError::Http(d) => format!("與 Google 通訊失敗：{d}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages() {
        let zh = Msg::new(Language::Zh);
        let en = Msg::new(Language::En);
        assert!(zh.signed_out().contains("已登出"));
        assert!(en.signed_out().contains("signed out"));
        let e = SyncError::Drive(DriveError::Network("x".into()));
        assert!(zh.sync_error(&e).contains("離線"));
        assert!(en.sync_error(&e).contains("network"));
        assert!(
            zh.action_failed(Op::Upload, "a.txt", "boom")
                .starts_with("上傳「a.txt」失敗")
        );
        let r = SyncReport {
            uploaded: 2,
            ..Default::default()
        };
        assert!(zh.summary(&r).contains("上傳 2"));
    }
}

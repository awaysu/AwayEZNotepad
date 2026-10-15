# 測試計畫

## 1. 自動化測試

```bash
cargo test                     # 全部（單元 + 整合）
cargo test --lib               # 單元測試
cargo test --test sync_engine  # 多裝置同步整合測試（假 Google Drive）
```

Google Drive API 以 `tests/support/fake_drive.rs` 的**行程內假伺服器**（axum）測試。它實作 AwayEZNotepad 用到的 Drive v3 子集合：`files.list`（解析 client 實際送出的查詢語法）、`files.get`（含 `alt=media`）、`files.create`（metadata 與 multipart、自訂 ID、重複 ID 回 409）、`files.update`（metadata 與 multipart）、`generateIds`、`changes.getStartPageToken`、`changes.list`（分頁）、`about.get`，以及 OAuth token endpoint。另支援故障注入：指定 HTTP 狀態碼、「已套用但回應遺失」、access token 過期、refresh token 撤銷、page token 失效、分頁大小。

`tests/support/mod.rs` 的 `Device` 模擬一台電腦（獨立 Notes 資料夾 + sync.db + engine），多台共用同一個假 Drive。

### 1.1 需求對照

| 需求 | 測試 |
|---|---|
| 新增筆記 → 其他裝置下載 | `initial_upload_and_download_between_devices` |
| 修改 → 其他裝置取得更新 | `edits_propagate_in_both_directions` |
| 新增資料夾（含空資料夾） | `initial_upload_and_download_between_devices` |
| 重新命名 / 移動（保留 File ID、不重建檔案） | `app_rename_and_move_keep_drive_ids` |
| 外部程式移動檔案 | `external_move_detected_by_content` |
| 刪除傳播、不被舊裝置復活、進垃圾桶 | `deletes_propagate_without_resurrection` |
| 離線新增/修改/刪除，重開程式後上傳 | `offline_changes_survive_restart_and_upload_later` |
| 同時修改衝突（保留兩份，衝突檔名含裝置） | `concurrent_edits_keep_both_versions` |
| 修改 vs 刪除衝突（雙向） | `delete_vs_edit_is_a_conflict_and_edit_wins` |
| 同步途中本機被編輯不被覆蓋 | `edit_during_sync_is_not_overwritten` |
| 使用者在 Drive 網頁修改/移動/新增/永久刪除 | `changes_made_in_drive_web_ui_are_detected` |
| HTTP 429 / 500 / 503 / 403 rate limit 重試 | `transient_http_errors_are_retried` |
| 持續 5xx：回報錯誤、之後恢復且不重複 | `persistent_server_errors_surface_and_recover` |
| 401 → Token Refresh | `expired_access_token_is_refreshed` |
| Refresh token 撤銷 → 需要重新登入、本機資料不動 | `revoked_refresh_token_requires_sign_in` |
| 重試冪等（回應遺失不重複建立） | `lost_create_response_does_not_duplicate` |
| 程式在建立後崩潰 → 恢復不重複 | `crash_after_create_is_recovered_without_duplicates` |
| Drive 資料夾被刪除 → 重建、本機不刪 | `trashed_app_folder_is_recreated_and_local_notes_kept` |
| Drive 資料夾被移動 | `moved_app_folder_keeps_working` |
| 第二台電腦找到既有資料夾 | `second_device_finds_existing_folder_instead_of_creating_one` |
| 首次登入合併既有本機筆記 | `first_sync_merges_existing_local_notes` |
| 切換 Google 帳號 | `account_switch_keeps_local_notes` |
| 大小寫差異（Linux ↔ Windows） | `names_differing_only_by_case_converge` |
| Windows 不合法檔名 | `invalid_remote_names_are_made_portable` |
| 大量筆記與子資料夾、分頁 | `many_files_with_pagination`（120 檔、24 資料夾、頁大小 7/9） |
| Page token 失效 | `expired_change_token_falls_back_to_full_listing` |
| 大量刪除保護 | `mass_deletion_requires_confirmation` |
| Notes 資料夾消失不刪雲端 | `missing_notes_folder_never_deletes_remote` |
| BOM / Unicode 位元組完全一致 | `bom_and_unicode_content_round_trip_byte_exact` |

單元測試（`cargo test --lib`）涵蓋：路徑安全與檔名規則、原子寫入、BOM/非 UTF-8、檔案管理（新增/更名/移動/刪除、大小寫更名、不覆蓋）、搜尋（位置、大小寫、未存內容、跳過二進位）、設定讀寫與正規化、SQLite migration（含拒絕較新 schema）、搬移日誌、規劃器的每條規則、PKCE（RFC 7636 測試向量）、授權 URL、multipart 格式、ZIP 備份還原與路徑穿越防護、舊版匯入（不覆蓋、不修改來源、設定解析）、衝突合併標記、編輯器行列計算與高亮。

## 2. 本次執行結果（Windows 10 x86_64，Rust 1.99）

- `cargo test`：單元 52 + 整合 28，全部通過。
- `cargo clippy --all-targets`：無警告。
- GUI 手動煙霧測試（Windows 10, 150% DPI）：啟動最大化、中文字型、三欄、樹、Todo、搜尋全部（含高亮）、點擊結果定位、編輯/插入分隔線/Ctrl+S 原子存檔、深色主題、啟動開啟上次筆記、設定視窗、Alt+F4 正常結束、設定保存。

## 3. 尚需人工驗證（本環境無法執行）

| 項目 | 原因 |
|---|---|
| 真實 Google 帳號 OAuth 登入、同意、refresh、撤銷 | 需要真實 Client ID 與瀏覽器操作 |
| 三台實體電腦透過真實 Google Drive 同步 | 需要真實帳號與裝置 |
| Linux Wayland 實機桌面、.rpm 安裝 | Linux 只在 Ubuntu 24.04 的 Xvfb（X11）下執行；.rpm 未在 RPM 系發行版安裝 |
| macOS 實機視窗操作 | macOS 只透過 SSH 啟動確認（SSH 無法截圖），未在螢幕前操作 |
| macOS Intel 執行 | universal 內的 x86_64 為交叉編譯，建置機沒有 Rosetta，未執行 |
| OS 憑證庫（Keychain、Secret Service） | 只在 Windows Credential Manager 環境 |
| 高 DPI 多螢幕、大型檔案（>2 MB）編輯效能 | 需實機觀察 |

### 3.1 人工測試清單

1. 不登入：新增/編輯/存檔/更名/移動/刪除（確認進資源回收筒）/搜尋/Todo/備份/還原/匯入舊版。
2. 登入 Google（瀏覽器流程）→ Drive 出現 `AwayEZNotepad` 資料夾，筆記為一般 `.txt`。
3. 電腦 A 新增、電腦 B「立即同步」→ 出現。
4. 兩台都離線修改同一筆記 → 先後上線 → 出現 `_conflict_` 副本與「⚠ 衝突」按鈕 → 衝突視窗比較與合併。
5. 拔網路線修改 → 狀態「離線」與待同步數 → 接回後自動同步。
6. 在 Drive 網頁修改筆記內容（用其他 App 開啟/上傳新版本）→ 下次檢查時更新。
7. 登出（勾選撤銷）→ 本機筆記仍在；以其他帳號登入 → 本機筆記合併上傳到新帳號。
8. 重新啟動後維持登入（憑證庫）。

## 4. 2.0.0 跨平台建置驗證（2026-10-15）

| 平台 | 機器 | 結果 |
|---|---|---|
| Windows 10 x86_64 | 開發機 | `cargo test` 94 通過、clippy 無警告；`scripts/package-windows.ps1` 產生已簽章安裝檔與 zip；靜默安裝→啟動→移除，筆記保留 |
| Ubuntu 24.04 x86_64 | Linux 建置機 | `cargo test` 94 通過、clippy、fmt；`scripts/package-linux.sh` 產生 .deb/.rpm/.tar.gz；`apt-get install --simulate` 相依正常；Xvfb 下啟動、開設定視窗各頁、截圖確認 |
| macOS 26 arm64 | Mac mini | `cargo test` 94 通過、clippy；`scripts/package-macos.sh` 產生 universal DMG，簽章、公證、staple、Gatekeeper `accepted`；arm64 啟動並建立資料夾，中文字型選到 PingFang TC |

建置時發現並修正：
- `notes/storage.rs` 只在 Unix 編譯的目錄 fsync 少了 `fs::` 前綴（Windows 編譯不到，Linux/macOS 編譯失敗）。
- 設定視窗中間的分隔線會撐滿整個螢幕高度，造成視窗過高、按鈕被擠出畫面。
- macOS 的 PingFang.ttc 位於系統字型資產資料夾，原本找不到而改用宋體。

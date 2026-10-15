# 同步設計（Local-First + Google Drive）

## 1. 原則

1. **本機優先**：所有編輯先寫入本機檔案（原子寫入），同步永遠是之後的背景工作。沒有網路、沒有登入時，所有本機功能照常運作。
2. **以 Drive File ID 作為身分**，路徑只是位置；更名/搬移保留同一個 Drive 檔案。
3. **以內容雜湊判斷變更**（本機 SHA-256；與 Drive 比對用 MD5 `md5Checksum`），不使用修改時間判斷內容是否相同。
4. **不靜默覆蓋**：雙方都改 → 兩份都保留；刪除 vs 修改 → 修改勝出並記錄衝突。
5. **刪除可復原**：本機刪除進 `Internal/Trash/<時間>/…`，雲端刪除進 Drive 垃圾桶（30 天內可救回），引擎從不永久刪除。

## 2. 狀態模型（三方比對）

SQLite `entries` 表記錄每個已同步項目的 **base**（雙方上次一致時的狀態）：

| 欄位 | 用途 |
|---|---|
| `uid` | 本機 Note ID |
| `local_path` | 本機目前相對路徑（App 內的更名/搬移會即時更新，見 `local_moves`） |
| `remote_id` | Drive File ID（唯一） |
| `base_parent_id`, `base_name` | 上次同步時在 Drive 的位置 |
| `base_sha256`, `base_md5`, `base_size` | 上次同步的內容版本 |
| `remote_version`, `remote_modified` | 遠端版本資訊 |
| `last_synced_at` | 上次成功同步時間 |

`remote_items` 是 Drive 資料夾的本機鏡像，透過 `changes.list` 增量維護；`meta.page_token` 存 Changes Page Token。

每一輪同步：

```text
ensure_root ─► recover_pending_ops ─► pull_remote (changes.list / 全量列舉)
   └─► loop (最多 8 次):
         apply local_moves ─► scan 本機 (雜湊快取) ─► planner(base, local, remote)
         ─► 大量刪除保護 ─► 依序執行動作 ─► 無動作則結束
```

### 2.1 判斷規則（`planner.rs`，純函式）

| 本機 \ 雲端 | 未變 | 修改 | 刪除 |
|---|---|---|---|
| **未變** | — | 下載（PullContent） | 刪除本機（進 Trash） |
| **修改** | 上傳（PushContent） | 內容相同→Rebase；不同→**衝突：保留兩份** | **衝突**：重新上傳本機版本 |
| **刪除** | 刪除雲端（進 Drive 垃圾桶） | **衝突**：從雲端還原 | 移除記錄 |

位置（父資料夾 + 名稱）獨立判斷：只有一方移動 → 套用到另一方；雙方移動到不同位置 → 保留本機名稱並記錄 `rename_rename` 衝突。資料夾移動時，子項目的 (parent, name) 不變，不需逐一處理。

未追蹤項目：
- 只在本機 → 建立資料夾 / 上傳。
- 只在雲端 → 建立資料夾 / 下載。
- 兩邊同路徑（例如首次登入合併）：資料夾直接連結；檔案內容相同直接連結，不同則視為衝突（保留兩份）。

資料夾刪除：只有當資料夾內所有東西都會被刪除時才刪除整個資料夾；若另一端在裡面新增或修改了檔案，資料夾會被保留/重建。

### 2.2 衝突處理（Keep Both Copies）

例：Windows 與 macOS 離線時都修改 `meeting.txt`，macOS 先連線上傳 B。Windows 同步時：

1. 下載 B，存成 `meeting_conflict_macOS_20261015_120000.txt`（裝置名取自 Drive 檔案的 `appProperties.awezDevice`）。
2. `meeting.txt` 的 base 改為 B，因此本機的 A 被視為「本機修改」並上傳。
3. 衝突副本當作新筆記上傳，所有裝置都看得到兩份內容。
4. 記錄於 `conflicts` 表，UI 顯示「⚠ 衝突」與衝突處理視窗：保留本機 / 保留另一版本 / 兩者都保留 / 手動合併（含 `<<<<<<<` 標記的合併編輯器）。被捨棄的版本進資源回收筒。

在使用者決定之前，兩份內容都完整存在，不會刪除任何一方。

### 2.3 並行控制與安全檢查

- **上傳前**：重新 `files.get` 取得目前 `md5Checksum`，若與 base 不同則中止（下一輪變成衝突）。Drive v3 沒有 If-Match/ETag 條件更新，因此「讀取檢查」與「更新」之間仍有約數百毫秒的競爭窗口；萬一發生，被覆蓋的版本仍保存在 Drive 的修訂歷史（Revisions），不會永久遺失。這是已知且文件化的殘餘風險。
- **下載後**：驗證內容 MD5 與中繼資料一致（下載途中被改則重試）。
- **寫入本機前**（持有 `FsLock`）：確認本機檔案仍是 base 內容、目標路徑仍空著；否則跳過，下一輪重新規劃。使用者在同步途中的編輯因此不會被覆蓋。
- **執行時重新計算目標路徑**：同一輪中父資料夾可能剛被移動。

## 3. 持久化操作佇列與冪等性

- 引擎是**狀態式**：要同步什麼，由「本機檔案 + 遠端鏡像 + base」推導，三者都已持久化，所以離線修改在重新啟動後不會消失（檔案本身就在磁碟上，與 base 比對即可得知）。
- `pending_ops`：每個遠端寫入在送出**之前**寫入 SQLite，在記錄結果的**同一個交易**中刪除。
- 建立檔案使用 `files.generateIds` **預先產生 ID** 並存入 pending op。若回應遺失或程式在建立後崩潰，重試時以同一個 ID 建立會得到 `409`，引擎改為讀取該檔並連結，**不會產生重複檔案**。
- 啟動時 `recover_pending_ops`：檢查殘留的 create 是否已到達 Drive，到達則連結，否則丟棄並重新規劃。
- 移動、更新、垃圾桶操作本身是冪等的。

## 4. 刪除與 Tombstone

- 刪除透過 File ID 傳播：其他裝置看到該 ID 被移除/丟進垃圾桶，而本機副本未修改 → 刪除本機副本。
- 舊裝置離線很久後上線，它的 entry 仍指向已刪除的 ID，所以不會把檔案「重新建立」回雲端（測試 `deletes_propagate_without_resurrection`）。
- 只有在該裝置**修改過**檔案時才會重新上傳（並記錄衝突），這是刻意的「修改勝過刪除」。
- `tombstones` 表另記錄被刪除的 ID 與路徑（保留 90 天）供診斷。

## 5. 大量刪除保護

若一輪要刪除 ≥ 10 個檔案且超過已同步筆記的一半（例如 Notes 資料夾被清空、外接碟未掛載、選錯資料夾），同步暫停並顯示確認對話框。Notes 資料夾不存在時則直接拒絕同步。

## 6. 跨平台檔名

- 路徑以不分大小寫的 key 比對；兩個只差大小寫的雲端檔案（Linux 建立）在 Windows/macOS 會以 `note (2).txt` 下載，接著把新名稱同步回 Drive，所有裝置收斂成一致且不衝突的名稱。
- Windows 不合法的字元（`<>:"/\|?*`）、結尾的點/空白、保留名稱（`CON`、`NUL`…）在下載時轉成安全名稱，並同步回 Drive。
- 新建/更名時就禁止不可攜的名稱。
- 以 `.` 開頭的檔案、`Thumbs.db`、`desktop.ini`、`*.tmp`、`*.swp`、`~$*` 不同步。
- 符號連結不跟隨、不同步。
- 超過 5 MB（設定可調 1–5 MB）的檔案不同步（multipart 上傳上限），但也不會被當作刪除。

## 7. Google Drive 資料夾

- 首次同步：以 `name='AwayEZNotepad' and 'root' in parents and mimeType=folder and trashed=false` 尋找，優先使用帶有 `appProperties.awezRoot=1` 且最舊的那個；找不到才建立。第二台電腦因此會找到同一個資料夾。
- 記住 Root Folder ID；資料夾被使用者**移動**到別處仍可運作（以 ID 追蹤）。
- 資料夾被**丟進垃圾桶或刪除**：本機筆記保留，重設對應關係，重新尋找/建立資料夾並重新上傳。
- 筆記以 `text/plain` 上傳（非 UTF-8/二進位檔用 `application/octet-stream`），不轉成 Google 文件。Google 文件、試算表、捷徑等會被忽略。
- 不建立任何分享連結或權限。

## 8. 帳號切換與 Notes 資料夾變更

- 登入的 email 與上次不同 → 清除 entries、鏡像、page token、root id，本機筆記保留並與新帳號的資料夾合併（同路徑同內容直接連結，不同內容保留兩份）。
- 變更 Notes 資料夾 → 同樣重設對應關係，避免把「新資料夾沒有的檔案」誤判為刪除。

## 9. 排程與錯誤處理

| 事件 | 行為 |
|---|---|
| 啟動 | 已登入且自動同步 → 立即同步 |
| 存檔 / 外部修改（檔案監控） | 3 秒 debounce 後同步（不會每次按鍵都送 API） |
| 定期 | 每 N 分鐘（預設 5）`changes.list` |
| Sync Now | 立即 |
| Pause | 不自動也不手動同步，直到 Resume |
| 401 | 強制 refresh access token 後重試一次；refresh 失敗（`invalid_grant`）→「需要重新登入」 |
| 429、5xx、403 `rateLimitExceeded`/`userRateLimitExceeded`、網路錯誤 | 單一請求指數退避重試 5 次（1s→32s，含 jitter，遵守 Retry-After）；仍失敗則整輪中止，worker 以 30s→10min 退避 |
| 連線失敗 | 狀態「離線」，顯示待同步數，自動重試 |
| 單一項目非暫時性錯誤 | 記錄後跳過，其他項目繼續 |
| page token 失效 | 全量重新列舉 |
| 程式關閉 | 最多等待 3 秒；未完成的請求由 pending_ops 在下次啟動處理 |

## 10. 使用 `drive.file` 權限的影響

`drive.file` 是非敏感、Google 建議的最小權限：App 只能看到**自己建立或使用者用它開啟的檔案**。影響：

- ✅ 同一個 OAuth Client（同一個 Google Cloud 專案）在不同電腦登入同一帳號，可存取彼此建立的筆記。
- ✅ 使用者在 Drive 網頁上修改、更名、移動、刪除這些檔案，都能偵測。
- ⚠ 使用者在 Drive 網頁上**手動上傳**到 AwayEZNotepad 資料夾的新檔案，App 看不到（不是 App 建立的）。請透過 AwayEZNotepad 新增筆記。
- 若需要看到手動上傳的檔案，可在 設定 → 雲端同步 → 進階 改用 `drive` 全權限，但這是受限範圍（restricted scope），公開發布需通過 Google 安全審查。
